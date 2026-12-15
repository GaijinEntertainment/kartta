package kartta_test

import (
	"cmp"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"dev.gaijin.team/go/kartta"
	"dev.gaijin.team/go/kartta/wire"
)

// The tests below rebuild, from wire calls alone, the facts that kartta-mcp's compact find_usages, read_definitions,
// find_call_path and grep print for the wire's fixture tree: each place a subject is used, with its line, how it uses
// the subject, the definition it sits in, the confidence its mark reads and whether a closure holds the call; each
// definition a name selects with its text; a chain of calls with each calling line and its marks, or how far a miss
// searched and the calls it could not follow; and each run of grep matches headed by the definition holding it.

// usage is one place a find_usages answer lists.
type usage struct {
	File       string
	Line       int
	Use        string
	Holder     string
	Confidence int
	InClosure  bool
}

func compareUsages(left, right usage) int {
	return cmp.Or(cmp.Compare(left.File, right.File), cmp.Compare(left.Line, right.Line))
}

// built opens the wire's fixture tree and builds it, or skips outside a checkout, where the fixture does not exist.
func built(t *testing.T) *kartta.Kartta {
	t.Helper()
	if _, err := os.Stat(filepath.Join("..", "..", "Cargo.lock")); errors.Is(err, fs.ErrNotExist) {
		t.Skip("outside a checkout: the fixture tree lives beside the crate, outside the module")
	}
	k := open(t, filepath.Join("..", "..", "crates", "kartta-ffi", "tests", "fixture"))
	if _, err := k.Build(t.Context(), wire.BuildOptions{}); err != nil {
		t.Fatal(err)
	}
	return k
}

// only answers the one part a query answered, failing the test on an error or any other count of parts.
func only[T any](matches *wire.Matches[T], err error) func(t *testing.T) T {
	return func(t *testing.T) T {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		if len(matches.Matches) != 1 {
			t.Fatalf("got %d parts, want 1: %+v", len(matches.Matches), matches)
		}
		return matches.Matches[0]
	}
}

// usages are the places find_usages lists for the symbol references answered: the callers a walk of one call reaches,
// as the compact tool walks a callable, and the sites that are not calls.
func usages(t *testing.T, k *kartta.Kartta, references wire.References) []usage {
	t.Helper()
	symbol := references.Symbol
	depth, line, none := 1, symbol.Line, 0
	walk := only(k.Callers(wire.WalkParams{
		Name: symbol.QualifiedName, PathPrefix: symbol.File, Line: &line, Lang: references.Graph,
		Depth: &depth, MaxSymbols: 500, CandidateLimit: &none,
	}))(t)
	var found []usage
	for _, reached := range walk.Reached {
		found = append(found, usage{reached.Symbol.File, reached.Line, "call", reached.Symbol.QualifiedName,
			reached.Confidence, reached.InClosure})
	}
	for _, site := range references.Sites {
		if !site.Call {
			found = append(found, usage{site.SiteOf.File, site.Line, site.Access, site.SiteOf.QualifiedName,
				site.Confidence, false})
		}
	}
	slices.SortFunc(found, compareUsages)
	return found
}

func Test_compactFindUsages(t *testing.T) {
	k := built(t)
	limit := 500

	t.Run("a function's callers, a call in a closure and a read as a value", func(t *testing.T) {
		references := only(k.References(wire.ReferencesParams{Name: "helper", Limit: &limit}))(t)

		got := usages(t, k, references)

		want := []usage{
			{"go/later.go", 5, "call", "main.later", 75, true},
			{"go/later.go", 9, "read", "main.hook", 75, false},
			{"go/run.go", 5, "call", "main.run", 80, false},
		}
		if !slices.Equal(got, want) {
			t.Errorf("usages of helper = %+v, want %+v", got, want)
		}
		if references.Counts.Calls != 2 || references.Counts.Reads != 1 {
			t.Errorf("counts of helper = %+v, want 2 calls and 1 read", references.Counts)
		}
	})

	t.Run("a file whose top level calls a function, at its line", func(t *testing.T) {
		references := only(k.References(wire.ReferencesParams{Name: "begin_area", Limit: &limit}))(t)

		want := []wire.FileScope{{File: "cpp/start.cpp", Confidence: 80, Depth: 1, Line: 3}}
		if references.Total != 0 || !slices.Equal(references.FileScope, want) {
			t.Errorf("begin_area: %d sites and file-level users %+v, want none and %+v", references.Total,
				references.FileScope, want)
		}
	})

	t.Run("one of several definitions, and a call of its name that bound none", func(t *testing.T) {
		line := 5
		references := only(k.References(wire.ReferencesParams{
			Name: "close", PathPrefix: "go/close.go", Line: &line, Limit: &limit,
		}))(t)

		got := usages(t, k, references)

		if references.Symbol.QualifiedName != "main.file.close" {
			t.Fatalf("close@go/close.go:5 selected %s", references.Symbol.QualifiedName)
		}
		if want := []usage{{"go/close.go", 12, "call", "main.shut", 85, false}}; !slices.Equal(got, want) {
			t.Errorf("usages of main.file.close = %+v, want %+v", got, want)
		}
		unbound := references.AmbiguousSites
		if references.Ambiguous != 1 || len(unbound) != 1 || unbound[0].Line != 13 || !unbound[0].Call ||
			unbound[0].SiteOf.QualifiedName != "main.shut" {
			t.Errorf("unbound calls of close = %d, %+v, want 1, the call at go/close.go:13 in main.shut",
				references.Ambiguous, unbound)
		}
	})

	t.Run("a trait's blanket impl, in a graph that records no use of a type", func(t *testing.T) {
		depth := 1 << 30
		implementations := only(k.Implementations(wire.ImplementationsParams{
			Name: "Shown", Depth: &depth, Limit: &limit,
		}))(t)
		stats, err := k.Stats()
		if err != nil {
			t.Fatal(err)
		}

		want := []wire.BlanketImpl{{File: "rust/shown.rs", Line: 5}}
		if len(implementations.Found) != 0 || !slices.Equal(implementations.BlanketImpls, want) {
			t.Errorf("implementors of Shown = %+v and blanket impls %+v, want none and %+v",
				implementations.Found, implementations.BlanketImpls, want)
		}
		rust := stats.Graphs[slices.IndexFunc(stats.Graphs, func(graph wire.GraphStats) bool {
			return graph.Name == "rust"
		})]
		if !rust.TypeUsesUnrecorded {
			t.Error("the rust graph does not say that it records no use of a type")
		}
	})

	t.Run("a file's users from other files, and what its graph counts as including it", func(t *testing.T) {
		file, depth := "go/run.go", 1
		segment, err := k.AnalyzeSegment(wire.SegmentParams{File: file, Depth: &depth})
		if err != nil {
			t.Fatal(err)
		}
		stats, err := k.Stats()
		if err != nil {
			t.Fatal(err)
		}

		var got []usage
		for _, symbol := range segment.Symbols {
			for _, caller := range symbol.Callers.Listed {
				got = append(got, usage{caller.Symbol.File, caller.Line, "call", caller.Symbol.QualifiedName,
					caller.Confidence, caller.InClosure})
			}
			if symbol.ValueReads == 0 {
				continue
			}
			line := symbol.Definition.Line
			reads := only(k.References(wire.ReferencesParams{
				Name: symbol.Definition.QualifiedName, PathPrefix: file, Line: &line, Access: "read", Limit: &limit,
			}))(t)
			for _, site := range reads.Sites {
				got = append(got, usage{site.SiteOf.File, site.Line, site.Access, site.SiteOf.QualifiedName,
					site.Confidence, false})
			}
		}
		got = slices.DeleteFunc(got, func(found usage) bool { return found.File == file })
		slices.SortFunc(got, compareUsages)

		want := []usage{
			{"go/later.go", 5, "call", "main.later", 75, true},
			{"go/later.go", 9, "read", "main.hook", 75, false},
			{"go/main.go", 4, "call", "main.main", 75, false},
		}
		if !slices.Equal(got, want) || len(segment.IncludedBy) != 0 {
			t.Errorf("users of %s = %+v, included by %v, want %+v and none", file, got, segment.IncludedBy, want)
		}
		goGraph := stats.Graphs[slices.IndexFunc(stats.Graphs, func(graph wire.GraphStats) bool {
			return graph.Name == segment.Graph
		})]
		includers := "the files whose import names this file's package, the same ones for every file of the package " +
			"and none for a _test.go file"
		if goGraph.Includers != includers {
			t.Errorf("the go graph counts %q as including a file, want %q", goGraph.Includers, includers)
		}
	})
}

func Test_compactReadDefinitions(t *testing.T) {
	k := built(t)

	t.Run("Name@path:line reads the one definition that starts there", func(t *testing.T) {
		line, limit := 9, 23
		found := only(k.Sources(wire.SourcesParams{
			Name: "close", PathPrefix: "go/close.go", Line: &line, Limit: &limit, MaxLineBytes: 1024,
		}))(t)

		if found.Total != 1 || len(found.Found) != 1 {
			t.Fatalf("close@go/close.go:9 selected %d, want 1", found.Total)
		}
		definition, source := found.Found[0].Definition, found.Found[0].Source
		got := fmt.Sprintf("%s:%d-%d %s %s", definition.File, definition.Line, definition.EndLine, definition.Kind,
			definition.QualifiedName)
		if want := "go/close.go:9-9 method main.conn.close"; got != want {
			t.Errorf("close@go/close.go:9 selected %s, want %s", got, want)
		}
		if source == nil || source.FirstLine != 9 || source.Text != "func (conn) close() {}" {
			t.Errorf("the source of close@go/close.go:9 = %+v, want its one line from line 9", source)
		}
	})

	t.Run("a line no definition of the name starts on names those that start elsewhere", func(t *testing.T) {
		line, limit := 7, 23
		matches, err := k.Definitions(wire.DefinitionsParams{
			Name: "close", PathPrefix: "go/close.go", Line: &line, Limit: &limit,
		})
		if err != nil {
			t.Fatal(err)
		}

		if len(matches.Matches) != 0 || matches.Unmatched == nil || matches.Unmatched.Kind != "off_line" {
			t.Fatalf("close@go/close.go:7 = %+v, want an off_line miss", matches)
		}
		var got []string
		for _, listed := range matches.Unmatched.Listed {
			got = append(got, fmt.Sprintf("%s:%d %s", listed.Definition.File, listed.Definition.Line,
				listed.Definition.QualifiedName))
		}
		want := []string{
			"go/close.go:5 main.file.close", "go/close.go:9 main.conn.close", "go/lib/closer.go:4 lib.closer.close",
			"go/reach.go:4 main.closer.close",
		}
		if matches.Unmatched.Total != 4 || !slices.Equal(got, want) {
			t.Errorf("close@go/close.go:7 names %d: %v, want 4: %v", matches.Unmatched.Total, got, want)
		}
	})

	t.Run("a file path reads its outline", func(t *testing.T) {
		outline, err := k.Outline(wire.OutlineParams{File: "go/run.go"})
		if err != nil {
			t.Fatal(err)
		}

		var got []string
		for _, symbol := range outline.Symbols {
			got = append(got, fmt.Sprintf("%d-%d %s %s", symbol.Line, symbol.EndLine, symbol.Kind, symbol.Signature))
		}
		want := []string{"4-6 func func run()", "8-8 func func helper()", "10-12 func func unused()"}
		if !slices.Equal(got, want) {
			t.Errorf("the outline of go/run.go = %v, want %v", got, want)
		}
	})
}

// lines is a definition's lines as the compact answers write them: start-end, or the one line it sits on.
func lines(definition wire.Definition) string {
	if definition.EndLine > definition.Line {
		return fmt.Sprintf("%d-%d", definition.Line, definition.EndLine)
	}
	return fmt.Sprint(definition.Line)
}

// place is a definition as the compact answers write it: its file, its lines, and its qualified name.
func place(definition wire.Definition) string {
	return fmt.Sprintf("%s:%s %s", definition.File, lines(definition), definition.QualifiedName)
}

// callLine is the line of hop's call, read over the wire from the source of the definition that makes it, trimmed, as
// the compact find_call_path reads it.
func callLine(t *testing.T, k *kartta.Kartta, hop wire.Reached) string {
	t.Helper()
	line, limit := hop.Symbol.Line, 1
	found := only(k.Sources(wire.SourcesParams{
		Name: hop.Symbol.QualifiedName, PathPrefix: hop.Symbol.File, Line: &line, Limit: &limit, MaxLineBytes: 200,
	}))(t)
	if len(found.Found) != 1 || found.Found[0].Source == nil {
		t.Fatalf("the source of %s: %+v", place(hop.Symbol), found)
	}
	source := found.Found[0].Source
	return strings.TrimSpace(strings.Split(source.Text, "\n")[hop.Line-source.FirstLine])
}

// chain is a found call path as the compact find_call_path writes it: its length, then each hop's definition and its
// calling line with the line's marks, then the reached definition.
func chain(t *testing.T, k *kartta.Kartta, path wire.CallPath) []string {
	t.Helper()
	if !path.Found {
		t.Fatalf("no chain from %s to %s: %+v", place(path.From), place(path.To), path)
	}
	calls := "calls"
	if len(path.Hops) == 1 {
		calls = "call"
	}
	got := []string{fmt.Sprintf("reached in %d %s:", len(path.Hops), calls)}
	for _, hop := range path.Hops {
		got = append(got, place(hop.Symbol), fmt.Sprintf("  %d%s: %s", hop.Line, marks(hop), callLine(t, k, hop)))
	}
	return append(got, place(path.To))
}

// marks are the marks of a hop's call, as the compact find_call_path writes them: the confidence tier below certain,
// the method it binds through, and a closure holding it.
func marks(hop wire.Reached) string {
	var written []string
	switch {
	case hop.Confidence < 50:
		written = append(written, "guess")
	case hop.Confidence < 80:
		written = append(written, "likely")
	}
	if hop.Through != nil {
		written = append(written, "through "+hop.Through.QualifiedName)
	}
	if hop.InClosure {
		written = append(written, "closure")
	}
	if len(written) == 0 {
		return ""
	}
	return " [" + strings.Join(written, ", ") + "]"
}

// pathParams are the params the compact find_call_path asks call_path with: 12 calls deep, a cap of 20000 functions,
// up to 500 of the calls a miss could not follow, and 5 candidates for each end.
func pathParams(from, to string) wire.CallPathParams {
	depth, candidates := 12, 5
	return wire.CallPathParams{From: from, To: to, Depth: &depth, MaxSymbols: 20_000, Unbound: 500,
		CandidateLimit: &candidates}
}

func Test_compactFindCallPath(t *testing.T) {
	k := built(t)

	t.Run("a chain with each calling line and the mark of a call bound by the module layout", func(t *testing.T) {
		got := chain(t, k, only(k.CallPath(pathParams("main", "helper")))(t))

		want := []string{
			"reached in 2 calls:",
			"go/main.go:3-5 main.main",
			"  4 [likely]: run()",
			"go/run.go:4-6 main.run",
			"  5: helper()",
			"go/run.go:8 main.helper",
		}
		if !slices.Equal(got, want) {
			t.Errorf("the chain from main to helper = %q, want %q", got, want)
		}
	})

	t.Run("a call made inside a closure, with the closure's mark", func(t *testing.T) {
		got := chain(t, k, only(k.CallPath(pathParams("later", "helper")))(t))

		want := []string{
			"reached in 1 call:",
			"go/later.go:3-7 main.later",
			"  5 [likely, closure]: helper()",
			"go/run.go:8 main.helper",
		}
		if !slices.Equal(got, want) {
			t.Errorf("the chain from later to helper = %q, want %q", got, want)
		}
	})

	t.Run("a miss with how far its start reaches and the call naming several definitions", func(t *testing.T) {
		path := only(k.CallPath(pathParams("shut", "helper")))(t)

		if path.Found || path.Truncated || path.AtDepthBound != 0 || path.Reach == nil {
			t.Fatalf("shut to helper = %+v, want a miss the cap did not stop, with its reach", path)
		}
		ends := fmt.Sprintf("from %s to %s", place(path.From), place(path.To))
		if want := "from go/close.go:11-14 main.shut to go/run.go:8 main.helper"; ends != want {
			t.Errorf("the ends of the miss = %q, want %q", ends, want)
		}
		reach := path.Reach
		if reach.Symbols != 1 || reach.Truncated || reach.Unresolved != 1 {
			t.Errorf("main.shut reaches %d functions, cut %t, with %d calls unfollowed, want 1, false and 1",
				reach.Symbols, reach.Truncated, reach.Unresolved)
		}
		var several []string
		for _, call := range reach.Unbound {
			if call.Miss != "ambiguous" {
				continue
			}
			receiver := ""
			if call.Receiver != nil && *call.Receiver != "" {
				receiver = *call.Receiver + "."
			}
			several = append(several, fmt.Sprintf("  %s:%d %s%s", call.Caller.File, call.Line, receiver, call.Callee))
		}
		if want := []string{"  go/close.go:13 close"}; !slices.Equal(several, want) {
			t.Errorf("the calls naming several definitions = %q, want %q", several, want)
		}
	})
}

// compactGrep writes grep's answer as the compact grep does for one pattern: the count, then each file with its match
// lines, each run of them headed by the definition holding it, where the definition does not start on the run's first
// line, or by none where none holds a run after one did.
func compactGrep(pattern string, grep *wire.Grep) []string {
	got := []string{fmt.Sprintf("== %s: %d lines in %d files", pattern, grep.Lines, len(grep.Files))}
	for _, file := range grep.Files {
		got = append(got, file.Path)
		records := file.Enclosing
		for _, line := range file.Lines {
			if len(records) > 0 && records[0].Line == line.Number {
				holder := records[0].Definition
				switch {
				case holder != nil && holder.Line == line.Number:
				case holder != nil:
					got = append(got, fmt.Sprintf("in %s (%s)", holder.QualifiedName, lines(*holder)))
				case len(records) < len(file.Enclosing):
					got = append(got, "in no named definition")
				}
				records = records[1:]
			}
			got = append(got, fmt.Sprintf("%d:%s", line.Number, line.Text))
		}
	}
	return got
}

func Test_compactGrep(t *testing.T) {
	k := built(t)

	t.Run("each run of matches is headed by the definition holding it, or by none after one", func(t *testing.T) {
		grep, err := k.Grep(t.Context(), wire.GrepParams{Patterns: []string{"helper"}, Limit: 300, Enclosing: true})
		if err != nil {
			t.Fatal(err)
		}

		got := compactGrep("helper", grep)

		want := []string{
			"== helper: 5 lines in 3 files",
			"go/later.go",
			"in main.later (3-7)",
			"5:\t\thelper()",
			"in no named definition",
			"9:var hook = helper",
			"go/run.go",
			"in main.run (4-6)",
			"5:\thelper()",
			"8:func helper() {}",
			"notes.txt",
			"2:A helper in go/run.go calls nothing.",
		}
		if !slices.Equal(got, want) {
			t.Errorf("the compact grep of helper = %q, want %q", got, want)
		}
		if !grep.Files[2].Graphless {
			t.Errorf("notes.txt is not graphless: %+v", grep.Files[2])
		}
	})

	t.Run("without enclosing a file carries no records", func(t *testing.T) {
		grep, err := k.Grep(t.Context(), wire.GrepParams{Patterns: []string{"helper"}, Limit: 300})
		if err != nil {
			t.Fatal(err)
		}

		for _, file := range grep.Files {
			if len(file.Enclosing) != 0 || file.Graphless {
				t.Errorf("%s carries enclosing records without the param: %+v", file.Path, file)
			}
		}
	})
}
