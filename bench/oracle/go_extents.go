// Extent of every function and method declaration in some Go files.
//
//	go run bench/oracle/go_extents.go <root> <file.go>...
//
// scip-go records no enclosing range for a definition, so the oracle harness
// cannot tell from the index which function a call is written in. Go's own
// parser can. For each declaration this prints one JSON line:
//
//	{"path": "args.go", "name": [line, col], "extent": [line, col, end_line, end_col]}
//
// Lines are 0-based and columns are 0-based byte offsets, the unit scip-go
// uses. The extent runs from the `func` keyword to just past the closing
// brace of the body, or of the signature when there is no body. A file that
// does not parse is skipped. Only the standard library is used.
package main

import (
	"encoding/json"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
)

type extent struct {
	Path   string `json:"path"`
	Name   [2]int `json:"name"`
	Extent [4]int `json:"extent"`
}

func main() {
	if len(os.Args) < 2 {
		fmt.Fprintln(os.Stderr, "usage: go_extents <root> <file.go>...")
		os.Exit(2)
	}
	root := os.Args[1]
	out := json.NewEncoder(os.Stdout)
	for _, rel := range os.Args[2:] {
		fset := token.NewFileSet()
		file, err := parser.ParseFile(fset, filepath.Join(root, rel), nil, parser.SkipObjectResolution)
		if err != nil {
			continue
		}
		for _, decl := range file.Decls {
			fn, ok := decl.(*ast.FuncDecl)
			if !ok {
				continue
			}
			name := fset.Position(fn.Name.Pos())
			start := fset.Position(fn.Pos())
			end := fset.Position(fn.End())
			record := extent{
				Path:   rel,
				Name:   [2]int{name.Line - 1, name.Column - 1},
				Extent: [4]int{start.Line - 1, start.Column - 1, end.Line - 1, end.Column - 1},
			}
			if err := out.Encode(record); err != nil {
				fmt.Fprintln(os.Stderr, err)
				os.Exit(1)
			}
		}
	}
}
