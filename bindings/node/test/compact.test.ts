/**
 * Rebuilds, from wire calls alone, the facts that kartta-mcp's compact find_usages, read_definitions, find_call_path
 * and grep print for the wire's fixture tree: each place a subject is used, with its line, how it uses the subject, the
 * definition it sits in, the confidence its mark reads and whether a closure holds the call; each definition a name
 * selects with its text; a chain of calls with each calling line and its marks, or how far a miss searched and the
 * calls it could not follow; and each run of grep matches headed by the definition holding it.
 *
 * @module
 */

import {fileURLToPath} from 'node:url';

import {beforeAll, describe, expect, test} from 'vite-plus/test';

import {Kartta} from '../src/kartta.ts';
import type {
	CallPath,
	CallPathParams,
	Definition,
	Grep,
	GrepFile,
	Matches,
	Reach,
	Reached,
	References,
	Segment,
	SegmentSymbol,
} from '../src/kartta.ts';

const fixture = fileURLToPath(new URL('../../../crates/kartta-ffi/tests/fixture', import.meta.url));

/** One place a find_usages answer lists. */
type Usage = {file: string; line: number; use: string; holder: string; confidence: number; inClosure: boolean};

function byPlace(left: Usage, right: Usage): number {
	return left.file.localeCompare(right.file) || left.line - right.line;
}

/** The one part a query answered. */
function only<T>(matches: Matches<T>): T {
	expect(matches.matches).toHaveLength(1);
	// SAFETY: the assertion above holds one part.
	// oxlint-disable-next-line typescript/no-non-null-assertion
	return matches.matches[0]!;
}

/** The symbols a segment overlaps, none for a file no graph holds. */
function symbolsOf(segment: Segment): SegmentSymbol[] {
	return segment.symbols ?? [];
}

/** Whether code reads `symbol` as a value outside a call, which the compact tool lists with a query of its own. */
function readsAsValue(symbol: SegmentSymbol): boolean {
	return (symbol.value_reads ?? 0) > 0;
}

let kartta: Kartta;

beforeAll(async () => {
	kartta = Kartta.open(fixture);
	await kartta.build();
	return () => {
		kartta.close();
	};
});

/**
 * The places find_usages lists for the symbol `references` answered: the callers a walk of one call reaches, as the
 * compact tool walks a callable, and the sites that are not calls.
 */
async function usages(references: References): Promise<Usage[]> {
	const {symbol} = references;
	const walk = only(
		await kartta.callers({
			name: symbol.qualified_name,
			path_prefix: symbol.file,
			line: symbol.line,
			lang: references.graph,
			depth: 1,
			max_symbols: 500,
			candidate_limit: 0,
		}),
	);
	const calls = walk.reached.map((reached) => ({
		file: reached.symbol.file,
		line: reached.line,
		use: 'call',
		holder: reached.symbol.qualified_name,
		confidence: reached.confidence,
		inClosure: reached.in_closure === true,
	}));
	const uses = references.sites
		.filter((site) => !site.call)
		.map((site) => ({
			file: site.site_of.file,
			line: site.line,
			use: site.access,
			holder: site.site_of.qualified_name,
			confidence: site.confidence,
			inClosure: false,
		}));
	return [...calls, ...uses].toSorted(byPlace);
}

describe('compact find_usages', () => {
	test("a function's callers, a call in a closure and a read as a value", async () => {
		const references = only(await kartta.references({name: 'helper', limit: 500}));

		expect(await usages(references)).toStrictEqual([
			{file: 'go/later.go', line: 5, use: 'call', holder: 'main.later', confidence: 75, inClosure: true},
			{file: 'go/later.go', line: 9, use: 'read', holder: 'main.hook', confidence: 75, inClosure: false},
			{file: 'go/run.go', line: 5, use: 'call', holder: 'main.run', confidence: 80, inClosure: false},
		]);
		expect([references.counts.calls, references.counts.reads]).toStrictEqual([2, 1]);
	});

	test('a file whose top level calls a function, at its line', async () => {
		const references = only(await kartta.references({name: 'begin_area', limit: 500}));

		expect(references.total).toBe(0);
		expect(references.file_scope).toStrictEqual([{file: 'cpp/start.cpp', confidence: 80, depth: 1, line: 3}]);
	});

	test('one of several definitions, and a call of its name that bound none', async () => {
		const references = only(await kartta.references({name: 'close', path_prefix: 'go/close.go', line: 5, limit: 500}));

		expect(references.symbol.qualified_name).toBe('main.file.close');
		expect(await usages(references)).toStrictEqual([
			{file: 'go/close.go', line: 12, use: 'call', holder: 'main.shut', confidence: 85, inClosure: false},
		]);
		expect(references.ambiguous).toBe(1);
		expect(
			references.ambiguous_sites?.map((site) => [site.site_of.qualified_name, site.line, site.call]),
		).toStrictEqual([['main.shut', 13, true]]);
	});

	test("a trait's blanket impl, in a graph that records no use of a type", async () => {
		const implementations = only(await kartta.implementations({name: 'Shown', depth: 2 ** 30, limit: 500}));
		const stats = await kartta.stats();

		expect(implementations.found).toStrictEqual([]);
		expect(implementations.blanket_impls).toStrictEqual([{file: 'rust/shown.rs', line: 5}]);
		expect(stats.graphs.find((graph) => graph.name === 'rust')?.type_uses_unrecorded).toBe(true);
	});

	test("a file's users from other files, and what its graph counts as including it", async () => {
		const file = 'go/run.go';
		const segment = await kartta.analyzeSegment({file, depth: 1});
		const stats = await kartta.stats();

		const symbols = symbolsOf(segment);
		const calls = symbols.flatMap((symbol) =>
			symbol.callers.listed.map((caller) => ({
				file: caller.symbol.file,
				line: caller.line,
				use: 'call',
				holder: caller.symbol.qualified_name,
				confidence: caller.confidence,
				inClosure: caller.in_closure === true,
			})),
		);
		const readers = await Promise.all(
			symbols
				.filter((symbol) => readsAsValue(symbol))
				.map(async ({definition}) =>
					only(
						await kartta.references({
							name: definition.qualified_name,
							path_prefix: file,
							line: definition.line,
							access: 'read',
							limit: 500,
						}),
					),
				),
		);
		const reads = readers.flatMap((references) =>
			references.sites.map((site) => ({
				file: site.site_of.file,
				line: site.line,
				use: site.access,
				holder: site.site_of.qualified_name,
				confidence: site.confidence,
				inClosure: false,
			})),
		);
		const found: Usage[] = [...calls, ...reads];

		expect(found.filter((usage) => usage.file !== file).toSorted(byPlace)).toStrictEqual([
			{file: 'go/later.go', line: 5, use: 'call', holder: 'main.later', confidence: 75, inClosure: true},
			{file: 'go/later.go', line: 9, use: 'read', holder: 'main.hook', confidence: 75, inClosure: false},
			{file: 'go/main.go', line: 4, use: 'call', holder: 'main.main', confidence: 75, inClosure: false},
		]);
		expect(segment.included_by).toStrictEqual([]);
		expect(stats.graphs.find((graph) => graph.name === segment.graph)?.includers).toBe(
			"the files whose import names this file's package, the same ones for every file of the package and none for a " +
				'_test.go file',
		);
	});
});

describe('compact read_definitions', () => {
	test('Name@path:line reads the one definition that starts there', async () => {
		const found = only(
			await kartta.sources({name: 'close', path_prefix: 'go/close.go', line: 9, limit: 23, max_line_bytes: 1024}),
		);

		expect(found.total).toBe(1);
		expect(
			found.found.map(({definition, source}) => [
				`${definition.file}:${definition.line}-${definition.end_line} ${definition.kind} ${definition.qualified_name}`,
				source?.first_line,
				source?.text,
			]),
		).toStrictEqual([['go/close.go:9-9 method main.conn.close', 9, 'func (conn) close() {}']]);
	});

	test('a line no definition of the name starts on names those that start elsewhere', async () => {
		const matches = await kartta.definitions({name: 'close', path_prefix: 'go/close.go', line: 7, limit: 23});

		expect(matches.matches).toStrictEqual([]);
		expect(matches.unmatched?.kind).toBe('off_line');
		expect(matches.unmatched?.total).toBe(4);
		expect(
			matches.unmatched?.listed.map(
				({definition}) => `${definition.file}:${definition.line} ${definition.qualified_name}`,
			),
		).toStrictEqual([
			'go/close.go:5 main.file.close',
			'go/close.go:9 main.conn.close',
			'go/lib/closer.go:4 lib.closer.close',
			'go/reach.go:4 main.closer.close',
		]);
	});

	test('a file path reads its outline', async () => {
		const outline = await kartta.outline({file: 'go/run.go'});

		expect(
			outline.symbols?.map((symbol) => `${symbol.line}-${symbol.end_line} ${symbol.kind} ${symbol.signature}`),
		).toStrictEqual(['4-6 func func run()', '8-8 func func helper()', '10-12 func func unused()']);
	});
});

/** A definition's lines as the compact answers write them: start-end, or the one line it sits on. */
function lines(definition: Definition): string {
	return definition.end_line > definition.line ? `${definition.line}-${definition.end_line}` : `${definition.line}`;
}

/** A definition as the compact answers write it: its file, its lines, and its qualified name. */
function place(definition: Definition): string {
	return `${definition.file}:${lines(definition)} ${definition.qualified_name}`;
}

/**
 * The line of `hop`'s call, read over the wire from the source of the definition that makes it, trimmed, as the compact
 * find_call_path reads it.
 */
async function callLine(hop: Reached): Promise<string> {
	const {symbol} = hop;
	const found = only(
		await kartta.sources({
			name: symbol.qualified_name,
			path_prefix: symbol.file,
			line: symbol.line,
			limit: 1,
			max_line_bytes: 200,
		}),
	);
	const source = found.found[0]?.source;
	return (source?.text.split('\n')[hop.line - (source?.first_line ?? 0)] ?? '').trim();
}

/**
 * A found call path as the compact find_call_path writes it: its length, then each hop's definition and its calling
 * line with the line's marks, then the reached definition.
 */
async function chain(found: CallPath): Promise<string[]> {
	const hops = await Promise.all(
		found.hops.map(async (hop) => [place(hop.symbol), `  ${hop.line}${marks(hop)}: ${await callLine(hop)}`]),
	);
	const calls = found.hops.length === 1 ? 'call' : 'calls';
	return [`reached in ${found.hops.length} ${calls}:`, ...hops.flat(), place(found.to)];
}

/** The confidence tier a call below certain reads, none for a certain one. */
function tier(confidence: number): string | undefined {
	if (confidence < 50) {
		return 'guess';
	}
	return confidence < 80 ? 'likely' : undefined;
}

/**
 * The marks of a hop's call, as the compact find_call_path writes them: the confidence tier below certain, the method
 * it binds through, and a closure holding it.
 */
function marks(hop: Reached): string {
	const through = hop.through === undefined ? undefined : `through ${hop.through.qualified_name}`;
	const closure = hop.in_closure === true ? 'closure' : undefined;
	const written = [tier(hop.confidence), through, closure].filter((mark) => mark !== undefined);
	return written.length === 0 ? '' : ` [${written.join(', ')}]`;
}

/**
 * The params the compact find_call_path asks `call_path` with: 12 calls deep, a cap of 20000 functions, up to 500 of
 * the calls a miss could not follow, and 5 candidates for each end.
 */
function pathParams(from: string, to: string): CallPathParams {
	return {from, to, depth: 12, max_symbols: 20_000, unbound: 500, candidate_limit: 5};
}

/** The calls a miss could not follow that name several definitions, as the compact find_call_path lists them. */
function namingSeveral(reach: Reach | undefined): string[] {
	return (reach?.unbound ?? [])
		.filter((call) => call.miss === 'ambiguous')
		.map((call) => {
			const receiver = call.receiver === undefined || call.receiver === '' ? '' : `${call.receiver}.`;
			return `  ${call.caller.file}:${call.line} ${receiver}${call.callee}`;
		});
}

describe('compact find_call_path', () => {
	test('a chain with each calling line and the mark of a call bound by the module layout', async () => {
		const found = only(await kartta.callPath(pathParams('main', 'helper')));

		expect(found.found).toBe(true);
		expect(await chain(found)).toStrictEqual([
			'reached in 2 calls:',
			'go/main.go:3-5 main.main',
			'  4 [likely]: run()',
			'go/run.go:4-6 main.run',
			'  5: helper()',
			'go/run.go:8 main.helper',
		]);
	});

	test("a call made inside a closure, with the closure's mark", async () => {
		const found = only(await kartta.callPath(pathParams('later', 'helper')));

		expect(found.found).toBe(true);
		expect(await chain(found)).toStrictEqual([
			'reached in 1 call:',
			'go/later.go:3-7 main.later',
			'  5 [likely, closure]: helper()',
			'go/run.go:8 main.helper',
		]);
	});

	test('a miss with how far its start reaches and the call naming several definitions', async () => {
		const missed = only(await kartta.callPath(pathParams('shut', 'helper')));

		expect([missed.found, missed.truncated, missed.at_depth_bound]).toStrictEqual([false, false, 0]);
		expect(`from ${place(missed.from)} to ${place(missed.to)}`).toBe(
			'from go/close.go:11-14 main.shut to go/run.go:8 main.helper',
		);
		expect([missed.reach?.symbols, missed.reach?.truncated, missed.reach?.unresolved]).toStrictEqual([1, false, 1]);
		expect(namingSeveral(missed.reach)).toStrictEqual(['  go/close.go:13 close']);
	});
});

/**
 * The head a record writes over the run of matches it starts, as the compact grep writes it: the definition holding the
 * run, unless the definition starts on the run's first line, or none where none holds a run after one did.
 */
function head(file: GrepFile, at: number): string[] {
	const record = file.enclosing?.[at];
	const holder = record?.definition;
	if (record === undefined || holder?.line === record.line) {
		return [];
	}
	if (holder === undefined) {
		return at === 0 ? [] : ['in no named definition'];
	}
	return [`in ${holder.qualified_name} (${lines(holder)})`];
}

/**
 * Grep's answer as the compact grep writes it for one pattern: the count, then each file with its match lines, each
 * run of them headed by the definition holding it.
 */
function compactGrep(pattern: string, grep: Grep): string[] {
	return [
		`== ${pattern}: ${grep.lines} lines in ${grep.files.length} files`,
		...grep.files.flatMap((file) => [
			file.path,
			...file.lines.flatMap((line) => {
				const at = file.enclosing?.findIndex((record) => record.line === line.number) ?? -1;
				return [...head(file, at), `${line.number}:${line.text}`];
			}),
		]),
	];
}

/** Whether a file carries anything the enclosing param asks for. */
function enclosed(file: GrepFile): boolean {
	return file.enclosing !== undefined || file.graphless !== undefined;
}

describe('compact grep', () => {
	test('each run of matches is headed by the definition holding it, or by none after one', async () => {
		const grep = await kartta.grep({patterns: ['helper'], limit: 300, enclosing: true});

		expect(compactGrep('helper', grep)).toStrictEqual([
			'== helper: 5 lines in 3 files',
			'go/later.go',
			'in main.later (3-7)',
			'5:\t\thelper()',
			'in no named definition',
			'9:var hook = helper',
			'go/run.go',
			'in main.run (4-6)',
			'5:\thelper()',
			'8:func helper() {}',
			'notes.txt',
			'2:A helper in go/run.go calls nothing.',
		]);
		expect(grep.files.map((file) => file.graphless === true)).toStrictEqual([false, false, true]);
	});

	test('without enclosing a file carries no records', async () => {
		const grep = await kartta.grep({patterns: ['helper'], limit: 300});

		expect(grep.files.some((file) => enclosed(file))).toBe(false);
	});
});
