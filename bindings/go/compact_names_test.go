package kartta_test

import (
	"os"
	"path/filepath"
	"slices"
	"testing"

	"dev.gaijin.team/go/kartta"
	"dev.gaijin.team/go/kartta/wire"
)

// The tests below rebuild, from wire calls alone, what kartta-mcp's compact tools print that the engine decides beside
// a query's parts: the order find_usages answers a name's definitions in, the order read_definitions lists them in,
// the mark each place a call or a use binds weakly reads, and the names a miss suggests.

// namesake is a definition a name selects, in the order find_usages answers or names it.
type namesake struct {
	Graph  string
	File   string
	Sites  int
	Picked bool
}

// mark is how sure a find_usages line reads: likely prints ~, guess prints ?, and a certain line prints none.
type mark struct {
	File      string
	Line      int
	Certainty string
}

// placed is a definition and the graph that holds it, by its file and qualified name.
type placed struct {
	Graph string
	File  string
	Name  string
}

func placedOf(listed []wire.GraphDefinition) []placed {
	found := make([]placed, 0, len(listed))
	for _, item := range listed {
		found = append(found, placed{item.Graph, item.Definition.File, item.Definition.QualifiedName})
	}
	return found
}

// namesTree builds a tree that defines parse in two Go packages, one of which calls it, and in Python.
func namesTree(t *testing.T) *kartta.Kartta {
	t.Helper()
	root := t.TempDir()
	for path, text := range map[string]string{
		"app/parse.go": "package app\n\nfunc parse() {}\n",
		"lib/parse.go": "package lib\n\nfunc parse() {}\n",
		"lib/use.go":   "package lib\n\nfunc use() {\n\tparse()\n}\n",
		"app/parse.py": "def parse():\n    pass\n",
	} {
		file := filepath.Join(root, filepath.FromSlash(path))
		if err := os.MkdirAll(filepath.Dir(file), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(file, []byte(text), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	k := open(t, root)
	if _, err := k.Build(t.Context(), wire.BuildOptions{}); err != nil {
		t.Fatal(err)
	}
	return k
}

func Test_compactOrderMarksAndSuggestions(t *testing.T) {
	names := namesTree(t)
	limit := 500

	t.Run("find_usages answers a name's definitions in the order namesakes lists", func(t *testing.T) {
		matches, err := names.References(wire.ReferencesParams{Name: "parse", Limit: &limit, CandidateLimit: &limit})
		if err != nil {
			t.Fatal(err)
		}

		got := make([]namesake, 0, len(matches.Namesakes))
		for _, item := range matches.Namesakes {
			got = append(got, namesake{item.Graph, item.Definition.File, item.Sites, item.Picked})
		}

		want := []namesake{
			{"go", "lib/parse.go", 1, true},
			{"python", "app/parse.py", 0, true},
			{"go", "app/parse.go", 0, false},
		}
		if !slices.Equal(got, want) {
			t.Errorf("namesakes of parse = %+v, want %+v", got, want)
		}
	})

	t.Run("read_definitions lists a name's definitions of several graphs as nearest merges them", func(t *testing.T) {
		matches, err := names.Definitions(wire.DefinitionsParams{Name: "parse", Limit: &limit})
		if err != nil {
			t.Fatal(err)
		}

		want := []placed{
			{"go", "app/parse.go", "app.parse"},
			{"go", "lib/parse.go", "lib.parse"},
			{"python", "app/parse.py", "app.parse.parse"},
		}
		if got := placedOf(matches.Nearest); !slices.Equal(got, want) {
			t.Errorf("nearest of parse = %+v, want %+v", got, want)
		}
	})

	t.Run("each line find_usages marks ~ reads likely, and an unmarked one certain", func(t *testing.T) {
		k := built(t)
		references := only(k.References(wire.ReferencesParams{Name: "helper", Limit: &limit}))(t)
		symbol := references.Symbol
		depth, line, none := 1, symbol.Line, 0
		walk := only(k.Callers(wire.WalkParams{
			Name: symbol.QualifiedName, PathPrefix: symbol.File, Line: &line, Lang: references.Graph,
			Depth: &depth, MaxSymbols: 500, CandidateLimit: &none,
		}))(t)

		var got []mark
		for _, reached := range walk.Reached {
			got = append(got, mark{reached.Symbol.File, reached.Line, reached.Certainty})
		}
		for _, site := range references.Sites {
			if !site.Call {
				got = append(got, mark{site.SiteOf.File, site.Line, site.Certainty})
			}
		}
		slices.SortFunc(got, func(left, right mark) int {
			return compareUsages(usage{File: left.File, Line: left.Line}, usage{File: right.File, Line: right.Line})
		})

		want := []mark{{"go/later.go", 5, "likely"}, {"go/later.go", 9, "likely"}, {"go/run.go", 5, ""}}
		if !slices.Equal(got, want) {
			t.Errorf("marks of helper = %+v, want %+v", got, want)
		}
	})

	t.Run("a miss suggests the names find_usages prints, on request alone", func(t *testing.T) {
		asked, err := names.References(wire.ReferencesParams{Name: "parse_cfg", Limit: &limit, Suggest: true})
		if err != nil {
			t.Fatal(err)
		}
		plain, err := names.References(wire.ReferencesParams{Name: "parse_cfg", Limit: &limit})
		if err != nil {
			t.Fatal(err)
		}

		want := []placed{
			{"go", "app/parse.go", "app.parse"},
			{"go", "lib/parse.go", "lib.parse"},
			{"python", "app/parse.py", "app.parse.parse"},
		}
		if got := placedOf(asked.Suggested); !slices.Equal(got, want) {
			t.Errorf("suggested for parse_cfg = %+v, want %+v", got, want)
		}
		if plain.Suggested != nil {
			t.Errorf("suggested unasked = %+v, want none", plain.Suggested)
		}
	})

	t.Run("find_call_path suggests for each end that selects nothing", func(t *testing.T) {
		k := built(t)
		depth := 4
		matches, err := k.CallPath(wire.CallPathParams{
			From: "begin_measure", To: "measure_area", Depth: &depth, MaxSymbols: 100, Suggest: true,
		})
		if err != nil {
			t.Fatal(err)
		}

		from := []placed{{"cpp", "cpp/measure.cpp", "measure"}, {"cpp", "cpp/start.cpp", "begin_area"}}
		to := []placed{
			{"cpp", "cpp/measure.cpp", "measure"},
			{"cpp", "cpp/circle.cpp", "Circle::area"},
			{"cpp", "cpp/circle.h", "Circle::area"},
			{"cpp", "cpp/shape.h", "Shape::area"},
			{"cpp", "cpp/start.cpp", "begin_area"},
		}
		if got := placedOf(matches.FromSuggested); !slices.Equal(got, from) {
			t.Errorf("from_suggested = %+v, want %+v", got, from)
		}
		if got := placedOf(matches.ToSuggested); !slices.Equal(got, to) {
			t.Errorf("to_suggested = %+v, want %+v", got, to)
		}
	})
}
