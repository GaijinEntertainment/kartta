/**
 * Rebuilds, from wire calls alone, what kartta-mcp's compact tools print that the engine decides beside a query's
 * parts: the order find_usages answers a name's definitions in, the order read_definitions lists them in, the mark each
 * place a call or a use binds weakly reads, and the names a miss suggests.
 *
 * @module
 */

import {mkdirSync, mkdtempSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {fileURLToPath} from 'node:url';

import {afterAll, beforeAll, describe, expect, test} from 'vite-plus/test';

import {Kartta} from '../src/kartta.ts';
import type {GraphDefinition, Matches, Namesake} from '../src/kartta.ts';

const fixture = fileURLToPath(new URL('../../../crates/kartta-ffi/tests/fixture', import.meta.url));

/** A tree that defines parse in two Go packages, one of which calls it, and in Python. */
const tree: Record<string, string> = {
	'app/parse.go': 'package app\n\nfunc parse() {}\n',
	'lib/parse.go': 'package lib\n\nfunc parse() {}\n',
	'lib/use.go': 'package lib\n\nfunc use() {\n\tparse()\n}\n',
	'app/parse.py': 'def parse():\n    pass\n',
};

/** A definition and its graph, by its file and qualified name. */
function placed(listed: GraphDefinition[] | undefined): Array<[string, string, string]> {
	return (listed ?? []).map((item) => [item.graph, item.definition.file, item.definition.qualified_name]);
}

/** A place find_usages lists, with the certainty its mark reads: empty for a certain one, which it leaves unmarked. */
type Mark = [file: string, line: number, certainty: string];

function markOf(file: string, line: number, certainty: string | undefined): Mark {
	return [file, line, certainty ?? ''];
}

function byPlace(left: Mark, right: Mark): number {
	return left[0].localeCompare(right[0]) || left[1] - right[1];
}

/** Each namesake by its graph, its file, its sites and whether its part picked it. */
function ordered(namesakes: Namesake[] | undefined): Array<[string, string, number, boolean]> {
	return (namesakes ?? []).map((item) => [item.graph, item.definition.file, item.sites, item.picked]);
}

/** The one part a query answered. */
function only<T>(matches: Matches<T>): T {
	expect(matches.matches).toHaveLength(1);
	// SAFETY: the assertion above holds one part.
	// oxlint-disable-next-line typescript/no-non-null-assertion
	return matches.matches[0]!;
}

let root: string;
let names: Kartta;
let fixed: Kartta;

beforeAll(async () => {
	root = mkdtempSync(path.join(tmpdir(), 'kartta-names-'));
	for (const [file, text] of Object.entries(tree)) {
		mkdirSync(path.dirname(path.join(root, file)), {recursive: true});
		writeFileSync(path.join(root, file), text);
	}
	names = Kartta.open(root);
	await names.build();
	fixed = Kartta.open(fixture);
	await fixed.build();
});

afterAll(() => {
	names.close();
	fixed.close();
	rmSync(root, {recursive: true, force: true});
});

describe('compact order, marks and suggestions', () => {
	test("find_usages answers a name's definitions in the order namesakes lists", async () => {
		const matches = await names.references({name: 'parse', limit: 500, candidate_limit: 500});

		const order = ordered(matches.namesakes);

		expect(order).toStrictEqual([
			['go', 'lib/parse.go', 1, true],
			['python', 'app/parse.py', 0, true],
			['go', 'app/parse.go', 0, false],
		]);
	});

	test("read_definitions lists a name's definitions of several graphs as nearest merges them", async () => {
		const matches = await names.definitions({name: 'parse', limit: 500});

		expect(placed(matches.nearest)).toStrictEqual([
			['go', 'app/parse.go', 'app.parse'],
			['go', 'lib/parse.go', 'lib.parse'],
			['python', 'app/parse.py', 'app.parse.parse'],
		]);
	});

	test('each line find_usages marks ~ reads likely, and an unmarked one certain', async () => {
		const references = only(await fixed.references({name: 'helper', limit: 500}));
		const {symbol} = references;
		const walk = only(
			await fixed.callers({
				name: symbol.qualified_name,
				path_prefix: symbol.file,
				line: symbol.line,
				lang: references.graph,
				depth: 1,
				max_symbols: 500,
				candidate_limit: 0,
			}),
		);

		const marks = [
			...walk.reached.map((reached) => markOf(reached.symbol.file, reached.line, reached.certainty)),
			...references.sites
				.filter((site) => !site.call)
				.map((site) => markOf(site.site_of.file, site.line, site.certainty)),
		].toSorted(byPlace);

		expect(marks).toStrictEqual([
			['go/later.go', 5, 'likely'],
			['go/later.go', 9, 'likely'],
			['go/run.go', 5, ''],
		]);
	});

	test('a miss suggests the names find_usages prints, on request alone', async () => {
		const asked = await names.references({name: 'parse_cfg', limit: 500, suggest: true});
		const plain = await names.references({name: 'parse_cfg', limit: 500});

		expect(placed(asked.suggested)).toStrictEqual([
			['go', 'app/parse.go', 'app.parse'],
			['go', 'lib/parse.go', 'lib.parse'],
			['python', 'app/parse.py', 'app.parse.parse'],
		]);
		expect(plain.suggested).toBeUndefined();
	});

	test('find_call_path suggests for each end that selects nothing', async () => {
		const matches = await fixed.callPath({
			from: 'begin_measure',
			to: 'measure_area',
			depth: 4,
			max_symbols: 100,
			suggest: true,
		});

		expect(placed(matches.from_suggested)).toStrictEqual([
			['cpp', 'cpp/measure.cpp', 'measure'],
			['cpp', 'cpp/start.cpp', 'begin_area'],
		]);
		expect(placed(matches.to_suggested)).toStrictEqual([
			['cpp', 'cpp/measure.cpp', 'measure'],
			['cpp', 'cpp/circle.cpp', 'Circle::area'],
			['cpp', 'cpp/circle.h', 'Circle::area'],
			['cpp', 'cpp/shape.h', 'Shape::area'],
			['cpp', 'cpp/start.cpp', 'begin_area'],
		]);
	});
});
