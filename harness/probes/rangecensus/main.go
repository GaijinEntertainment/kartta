// rangecensus lists every one-name Go range statement a tree holds over a channel or a function iterator, by go/types.
// Usage: go run . <tree> [--list]. Imports outside the standard library do not resolve, so the counts are a floor.
package main

import (
	"fmt"
	"go/ast"
	"go/importer"
	"go/parser"
	"go/token"
	"go/types"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

func main() {
	root := os.Args[1]
	list := len(os.Args) > 2 && os.Args[2] == "--list"
	dirs := map[string][]string{}
	_ = filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return nil
		}
		if entry.IsDir() && entry.Name() == ".git" {
			return filepath.SkipDir
		}
		if !entry.IsDir() && strings.HasSuffix(path, ".go") {
			dirs[filepath.Dir(path)] = append(dirs[filepath.Dir(path)], path)
		}
		return nil
	})
	fset := token.NewFileSet()
	imp := importer.ForCompiler(fset, "source", nil)
	tally := map[string]int{}
	for dir, files := range dirs {
		packages := map[string][]*ast.File{}
		for _, file := range files {
			parsed, err := parser.ParseFile(fset, file, nil, parser.SkipObjectResolution)
			if err == nil {
				packages[parsed.Name.Name] = append(packages[parsed.Name.Name], parsed)
			}
		}
		for name, parsed := range packages {
			census(fset, imp, dir+":"+name, parsed, root, list, tally)
		}
	}
	keys := make([]string, 0, len(tally))
	for key := range tally {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	for _, key := range keys {
		fmt.Println(tally[key], key)
	}
}

func census(
	fset *token.FileSet, imp types.Importer, path string, files []*ast.File, root string, list bool, tally map[string]int,
) {
	info := &types.Info{Types: map[ast.Expr]types.TypeAndValue{}, Uses: map[*ast.Ident]types.Object{}}
	config := types.Config{Importer: imp, Error: func(error) {}, FakeImportC: true}
	pkg, _ := config.Check(path, fset, files, info)
	for _, file := range files {
		ast.Inspect(file, func(node ast.Node) bool {
			loop, ok := node.(*ast.RangeStmt)
			if !ok || loop.Tok != token.DEFINE || loop.Key == nil || loop.Value != nil {
				return true
			}
			written := info.TypeOf(loop.X)
			if written == nil {
				return true
			}
			var class, element string
			switch under := written.Underlying().(type) {
			case *types.Chan:
				class, element = "chan", elementShape(under.Elem())
			case *types.Signature:
				class = "func"
			default:
				return true
			}
			_, named := types.Unalias(written).(*types.Named)
			_, aliased := written.(*types.Alias)
			key := fmt.Sprintf("%s %s named=%v alias=%v element=%s", class, shape(loop.X, info, pkg), named, aliased, element)
			tally[key]++
			if list {
				at := fset.Position(loop.Pos())
				rel, _ := filepath.Rel(root, at.Filename)
				fmt.Printf("%s:%d %s %s\n", rel, at.Line, key, written)
			}
			return true
		})
	}
}

func elementShape(element types.Type) string {
	switch element.Underlying().(type) {
	case *types.Slice, *types.Array, *types.Map, *types.Chan:
		if _, literal := types.Unalias(element).(*types.Named); !literal {
			return "container"
		}
	}
	return "plain"
}

func shape(value ast.Expr, info *types.Info, pkg *types.Package) string {
	switch value := value.(type) {
	case *ast.ParenExpr:
		return shape(value.X, info, pkg)
	case *ast.Ident:
		if variable, ok := info.Uses[value].(*types.Var); ok && variable.Parent() == pkg.Scope() {
			return "package-var"
		}
		return "local"
	case *ast.SelectorExpr:
		if variable, ok := info.Uses[value.Sel].(*types.Var); ok && variable.IsField() {
			return "field"
		}
		return "selector"
	case *ast.CallExpr:
		return "call"
	case *ast.IndexExpr:
		return "index"
	case *ast.UnaryExpr:
		return "unary"
	}
	return "other"
}
