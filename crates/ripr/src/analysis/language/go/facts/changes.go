package main

// Changed-behaviour sites. The old and new version of each function are walked
// together; every place they differ becomes one site that can be evaluated both
// ways: a condition, a returned or assigned value, or an inserted statement.

import (
	"bytes"
	"go/ast"
	"go/constant"
	"go/parser"
	"go/printer"
	"go/token"
	"go/types"
	"strconv"
	"strings"
)

type siteKind string

const (
	siteCond    siteKind = "condition"       // a condition reads differently
	siteNewCond siteKind = "added_condition" // a branch that did not exist
	siteValue   siteKind = "value"           // a returned, assigned or passed value reads differently
	siteNewStmt siteKind = "added_statement" // a statement that did not exist
	siteOpaque  siteKind = "unmodelled"      // a change this producer cannot evaluate both ways
)

type site struct {
	kind  siteKind
	owner *fn
	node  ast.Node   // node in the new version
	old   ast.Expr   // paired old expression, when there is one
	olds  []ast.Expr // results of the old return statement, when node is one
	line  int
	end   int
	newFn bool
}

func text(fset *token.FileSet, n ast.Node) string {
	if n == nil {
		return ""
	}
	var b bytes.Buffer
	printer.Fprint(&b, fset, n)
	return b.String()
}

func oneLine(s string) string { return strings.Join(strings.Fields(s), " ") }

type differ struct {
	g     *graph
	old   *token.FileSet
	owner *fn
	added map[int]bool
	out   []*site
}

func declKey(d *ast.FuncDecl) string {
	if d.Recv == nil || len(d.Recv.List) == 0 {
		return d.Name.Name
	}
	t := d.Recv.List[0].Type
	for {
		switch x := t.(type) {
		case *ast.StarExpr:
			t = x.X
			continue
		case *ast.IndexExpr:
			t = x.X
			continue
		case *ast.IndexListExpr:
			t = x.X
			continue
		case *ast.ParenExpr:
			t = x.X
			continue
		case *ast.Ident:
			return x.Name + "." + d.Name.Name
		}
		return "?." + d.Name.Name
	}
}

// changedSites pairs the functions of one file with their previous version.
func changedSites(g *graph, file string, oldSrc []byte, added map[int]bool) ([]*site, bool) {
	oldSet := token.NewFileSet()
	oldDecls := map[string]*ast.FuncDecl{}
	parsedOld := true
	if len(oldSrc) > 0 {
		f, err := parser.ParseFile(oldSet, "old.go", oldSrc, parser.SkipObjectResolution)
		if err != nil {
			parsedOld = false
		}
		if f != nil {
			keepImports(g, file, f)
			for _, d := range f.Decls {
				switch d := d.(type) {
				case *ast.FuncDecl:
					oldDecls[declKey(d)] = d
				case *ast.GenDecl:
					keepConsts(g, file, d)
				}
			}
		}
	}
	var out []*site
	for _, id := range sortedKeys(g.fns) {
		n := g.fns[id]
		if n.test || n.decl.Body == nil || g.p.fset.Position(n.decl.Pos()).Filename != file {
			continue
		}
		from, to := g.p.fset.Position(n.decl.Pos()).Line, g.p.fset.Position(n.decl.End()).Line
		touched := false
		for l := from; l <= to; l++ {
			if added[l] {
				touched = true
				break
			}
		}
		if !touched {
			continue
		}
		d := &differ{g: g, old: oldSet, owner: n, added: added}
		od := oldDecls[declKey(n.decl)]
		if od == nil || od.Body == nil {
			d.inserted(n.decl.Body.List, true)
		} else {
			d.stmts(od.Body.List, n.decl.Body.List)
		}
		out = append(out, d.out...)
	}
	return out, parsedOld
}

// keepImports makes packages that the change stopped importing known again, so
// that old expressions which use them can still be evaluated.
func keepImports(g *graph, file string, old *ast.File) {
	for _, u := range g.p.units {
		for _, f := range u.files {
			if g.p.fset.Position(f.Package).Filename != file {
				continue
			}
			scope := u.pkg.Scope().Innermost(f.Name.End())
			if scope == nil {
				continue
			}
			for _, s := range old.Imports {
				path, err := strconv.Unquote(s.Path.Value)
				if err != nil || path == "C" || path == "unsafe" {
					continue
				}
				pkg, err := (mapImporter{g.p, nil}).Import(path)
				if err != nil || pkg == nil {
					continue
				}
				name := pkg.Name()
				if s.Name != nil {
					name = s.Name.Name
				}
				if name == "." || name == "_" || scope.Lookup(name) != nil || u.pkg.Scope().Lookup(name) != nil {
					continue
				}
				scope.Insert(types.NewPkgName(token.NoPos, u.pkg, name, pkg))
			}
		}
	}
}

// keepConsts makes literal constants that the change removed or renamed known
// again, so that old expressions which use them can still be evaluated.
func keepConsts(g *graph, file string, d *ast.GenDecl) {
	if d.Tok != token.CONST {
		return
	}
	for _, n := range g.fns {
		if g.p.fset.Position(n.decl.Pos()).Filename != file || n.test {
			continue
		}
		pkg := n.u.pkg
		for _, s := range d.Specs {
			vs, ok := s.(*ast.ValueSpec)
			if !ok || vs.Type != nil || len(vs.Names) != len(vs.Values) {
				continue
			}
			for i, name := range vs.Names {
				lit, ok := vs.Values[i].(*ast.BasicLit)
				if !ok || pkg.Scope().Lookup(name.Name) != nil {
					continue
				}
				v := constant.MakeFromLiteral(lit.Value, lit.Kind, 0)
				pkg.Scope().Insert(types.NewConst(token.NoPos, pkg, name.Name, literalType[lit.Kind], v))
			}
		}
		return
	}
}

var literalType = map[token.Token]types.Type{
	token.INT: types.Typ[types.UntypedInt], token.FLOAT: types.Typ[types.UntypedFloat], token.STRING: types.Typ[types.UntypedString],
	token.CHAR: types.Typ[types.UntypedRune], token.IMAG: types.Typ[types.UntypedComplex],
}

// folded writes an expression with its constants replaced by their values, so
// that a renamed constant does not look like a change.
func folded(fs *token.FileSet, info *types.Info, x ast.Expr) string {
	if tv, ok := info.Types[x]; ok && tv.Value != nil {
		return tv.Value.ExactString()
	}
	switch x := x.(type) {
	case *ast.ParenExpr:
		return folded(fs, info, x.X)
	case *ast.BinaryExpr:
		return "(" + folded(fs, info, x.X) + x.Op.String() + folded(fs, info, x.Y) + ")"
	case *ast.UnaryExpr:
		return x.Op.String() + folded(fs, info, x.X)
	case *ast.CallExpr:
		s := folded(fs, info, x.Fun) + "("
		for _, a := range x.Args {
			s += folded(fs, info, a) + ","
		}
		return s + ")"
	}
	return oneLine(text(fs, x))
}

func (d *differ) add(k siteKind, n ast.Node, old ast.Expr, newFn bool) {
	p := d.g.p.fset
	s := &site{kind: k, owner: d.owner, node: n, old: old, line: p.Position(n.Pos()).Line, end: p.Position(n.End()).Line, newFn: newFn}
	d.out = append(d.out, s)
}

func (d *differ) same(o, n ast.Node) bool {
	return oneLine(text(d.old, o)) == oneLine(text(d.g.p.fset, n))
}

// stmts aligns two statement lists on their unchanged members and pairs what
// is left between them in order.
func (d *differ) stmts(old, new []ast.Stmt) {
	ot, nt := make([]string, len(old)), make([]string, len(new))
	for i, s := range old {
		ot[i] = oneLine(text(d.old, s))
	}
	for i, s := range new {
		nt[i] = oneLine(text(d.g.p.fset, s))
	}
	m, k := len(old), len(new)
	lcs := make([][]int, m+1)
	for i := range lcs {
		lcs[i] = make([]int, k+1)
	}
	for i := m - 1; i >= 0; i-- {
		for j := k - 1; j >= 0; j-- {
			if ot[i] == nt[j] {
				lcs[i][j] = lcs[i+1][j+1] + 1
			} else {
				lcs[i][j] = max(lcs[i+1][j], lcs[i][j+1])
			}
		}
	}
	i, j := 0, 0
	var ro, rn []ast.Stmt
	flush := func() { d.pairRun(ro, rn); ro, rn = nil, nil }
	for i < m || j < k {
		switch {
		case i < m && j < k && ot[i] == nt[j]:
			flush()
			i, j = i+1, j+1
		case j < k && (i == m || lcs[i][j+1] >= lcs[i+1][j]):
			rn = append(rn, new[j])
			j++
		default:
			ro = append(ro, old[i])
			i++
		}
	}
	flush()
}

func shape(s ast.Stmt) string {
	switch s := s.(type) {
	case *ast.IfStmt:
		return "if"
	case *ast.ReturnStmt:
		return "return"
	case *ast.AssignStmt:
		if len(s.Lhs) > 0 {
			if id, ok := s.Lhs[0].(*ast.Ident); ok {
				return "assign " + id.Name
			}
		}
		return "assign"
	case *ast.ExprStmt:
		return "expr"
	case *ast.ForStmt:
		return "for"
	case *ast.RangeStmt:
		return "range"
	case *ast.SwitchStmt:
		return "switch"
	case *ast.TypeSwitchStmt:
		return "typeswitch"
	case *ast.BlockStmt:
		return "block"
	case *ast.DeferStmt:
		return "defer"
	}
	return "other"
}

func (d *differ) pairRun(old, new []ast.Stmt) {
	i := 0
	for _, n := range new {
		k := -1
		for j := i; j < len(old); j++ {
			if shape(old[j]) == shape(n) && d.similar(old[j], n) {
				k = j
				break
			}
		}
		if k < 0 {
			d.inserted([]ast.Stmt{n}, false)
			continue
		}
		i = k + 1
		d.stmt(old[k], n)
	}
}

// similar keeps an inserted `if` from being paired with an unrelated one.
func (d *differ) similar(o, n ast.Stmt) bool {
	oi, ok := o.(*ast.IfStmt)
	if !ok {
		return true
	}
	ni := n.(*ast.IfStmt)
	if d.same(oi.Body, ni.Body) || d.same(oi.Cond, ni.Cond) || d.swapped(oi, ni) {
		return true
	}
	oIds, nIds := idents(oi.Cond), idents(ni.Cond)
	hit := 0
	for k := range oIds {
		if nIds[k] {
			hit++
		}
	}
	return hit > 0
}

func idents(n ast.Node) map[string]bool {
	m := map[string]bool{}
	ast.Inspect(n, func(x ast.Node) bool {
		if id, ok := x.(*ast.Ident); ok && id.Name != "nil" && id.Name != "err" {
			m[id.Name] = true
		}
		return true
	})
	return m
}

func (d *differ) stmt(o, n ast.Stmt) {
	switch n := n.(type) {
	case *ast.IfStmt:
		o := o.(*ast.IfStmt)
		if (o.Init == nil) != (n.Init == nil) || (o.Init != nil && !d.same(o.Init, n.Init)) {
			if n.Init != nil {
				if o.Init != nil && shape(o.Init) == shape(n.Init) {
					d.stmt(o.Init, n.Init)
				} else {
					d.add(siteOpaque, n.Init, nil, false)
				}
			}
		}
		if d.swapped(o, n) {
			// The branches changed places, so the old condition is the opposite.
			d.add(siteCond, n.Cond, &ast.UnaryExpr{OpPos: n.Cond.Pos(), Op: token.NOT, X: &ast.ParenExpr{X: o.Cond}}, false)
			return
		}
		if !d.same(o.Cond, n.Cond) {
			d.add(siteCond, n.Cond, o.Cond, false)
		}
		d.stmts(o.Body.List, n.Body.List)
		switch {
		case n.Else == nil:
		case o.Else == nil:
			d.inserted([]ast.Stmt{n.Else}, false)
		default:
			d.stmts(elseList(o.Else), elseList(n.Else))
		}
	case *ast.BlockStmt:
		d.stmts(o.(*ast.BlockStmt).List, n.List)
	case *ast.ReturnStmt:
		o := o.(*ast.ReturnStmt)
		if len(o.Results) != len(n.Results) {
			d.add(siteOpaque, n, nil, false)
			if len(o.Results) > 0 && len(n.Results) > 0 {
				s := d.out[len(d.out)-1]
				s.kind, s.olds = siteValue, o.Results
			}
			return
		}
		for i := range n.Results {
			d.expr(o.Results[i], n.Results[i])
		}
	case *ast.AssignStmt:
		o := o.(*ast.AssignStmt)
		if len(o.Rhs) != len(n.Rhs) || len(o.Lhs) != len(n.Lhs) || o.Tok != n.Tok {
			d.add(siteOpaque, n, nil, false)
			return
		}
		for i := range n.Lhs {
			if !d.same(o.Lhs[i], n.Lhs[i]) {
				d.add(siteOpaque, n, nil, false)
				return
			}
		}
		for i := range n.Rhs {
			d.expr(o.Rhs[i], n.Rhs[i])
		}
	case *ast.ExprStmt:
		d.expr(o.(*ast.ExprStmt).X, n.X)
	case *ast.ForStmt:
		o := o.(*ast.ForStmt)
		if o.Cond != nil && n.Cond != nil && !d.same(o.Cond, n.Cond) {
			d.add(siteCond, n.Cond, o.Cond, false)
		} else if (o.Cond == nil) != (n.Cond == nil) {
			d.add(siteOpaque, n, nil, false)
		}
		d.stmts(o.Body.List, n.Body.List)
	case *ast.RangeStmt:
		o := o.(*ast.RangeStmt)
		if !d.same(o.X, n.X) {
			d.expr(o.X, n.X)
		}
		d.stmts(o.Body.List, n.Body.List)
	case *ast.SwitchStmt:
		o := o.(*ast.SwitchStmt)
		if (o.Tag == nil) != (n.Tag == nil) {
			d.add(siteOpaque, n, nil, false)
			return
		}
		if n.Tag != nil && !d.same(o.Tag, n.Tag) {
			d.expr(o.Tag, n.Tag)
		}
		d.clauses(o.Body.List, n.Body.List)
	case *ast.TypeSwitchStmt:
		d.clauses(o.(*ast.TypeSwitchStmt).Body.List, n.Body.List)
	default:
		d.add(siteOpaque, n, nil, false)
	}
}

// swapped says whether the two branches changed places.
func (d *differ) swapped(o, n *ast.IfStmt) bool {
	return o.Else != nil && n.Else != nil && !d.same(o.Body, n.Body) &&
		d.same(o.Body, asBlock(n.Else)) && d.same(asBlock(o.Else), n.Body)
}

func asBlock(s ast.Stmt) *ast.BlockStmt {
	if b, ok := s.(*ast.BlockStmt); ok {
		return b
	}
	return &ast.BlockStmt{List: []ast.Stmt{s}}
}

func elseList(s ast.Stmt) []ast.Stmt {
	if b, ok := s.(*ast.BlockStmt); ok {
		return b.List
	}
	return []ast.Stmt{s}
}

func (d *differ) clauses(old, new []ast.Stmt) {
	key := func(fs *token.FileSet, c *ast.CaseClause) string {
		if c.List == nil {
			return "default"
		}
		var b strings.Builder
		for _, e := range c.List {
			b.WriteString(oneLine(text(fs, e)) + ",")
		}
		return b.String()
	}
	prev := map[string]*ast.CaseClause{}
	for _, s := range old {
		c := s.(*ast.CaseClause)
		prev[key(d.old, c)] = c
	}
	for _, s := range new {
		c := s.(*ast.CaseClause)
		if o := prev[key(d.g.p.fset, c)]; o != nil {
			d.stmts(o.Body, c.Body)
			continue
		}
		d.add(siteNewCond, c, nil, false)
		d.nested(c.Body, false)
	}
}

// expr descends to a closure body when only that changed; otherwise the whole
// value is the site.
func (d *differ) expr(o, n ast.Expr) {
	if d.same(o, n) {
		return
	}
	if of, ok := o.(*ast.FuncLit); ok {
		if nf, ok := n.(*ast.FuncLit); ok {
			d.stmts(of.Body.List, nf.Body.List)
			return
		}
	}
	if oc, ok := o.(*ast.CallExpr); ok {
		if nc, ok := n.(*ast.CallExpr); ok && len(oc.Args) == len(nc.Args) && d.same(oc.Fun, nc.Fun) {
			lit := false
			for i := range nc.Args {
				if _, ok := nc.Args[i].(*ast.FuncLit); ok && !d.same(oc.Args[i], nc.Args[i]) {
					lit = true
				}
			}
			if lit {
				for i := range nc.Args {
					d.expr(oc.Args[i], nc.Args[i])
				}
				return
			}
		}
	}
	d.add(siteValue, n, o, false)
}

// inserted records statements with no counterpart in the old version.
func (d *differ) inserted(list []ast.Stmt, newFn bool) {
	for _, s := range list {
		switch s := s.(type) {
		case *ast.IfStmt:
			d.add(siteNewCond, s.Cond, nil, newFn)
			d.nested(s.Body.List, newFn)
			if s.Else != nil {
				d.nested([]ast.Stmt{s.Else}, newFn)
			}
		case *ast.BlockStmt:
			d.inserted(s.List, newFn)
		case *ast.ForStmt:
			d.add(siteNewStmt, s, nil, newFn)
			d.nested(s.Body.List, newFn)
		case *ast.RangeStmt:
			d.add(siteNewStmt, s, nil, newFn)
			d.nested(s.Body.List, newFn)
		case *ast.SwitchStmt:
			for _, c := range s.Body.List {
				cc := c.(*ast.CaseClause)
				d.add(siteNewCond, cc, nil, newFn)
				d.nested(cc.Body, newFn)
			}
		case *ast.TypeSwitchStmt:
			for _, c := range s.Body.List {
				cc := c.(*ast.CaseClause)
				d.add(siteNewCond, cc, nil, newFn)
				d.nested(cc.Body, newFn)
			}
		case *ast.DeclStmt, *ast.EmptyStmt, *ast.BranchStmt, *ast.LabeledStmt:
		default:
			d.add(siteNewStmt, s, nil, newFn)
		}
	}
}

// nested keeps only the conditions inside an inserted branch: its plain
// statements run exactly when the branch does.
func (d *differ) nested(list []ast.Stmt, newFn bool) {
	keep := len(d.out)
	d.inserted(list, newFn)
	out := d.out[:keep]
	for _, s := range d.out[keep:] {
		if s.kind == siteNewCond {
			out = append(out, s)
		}
	}
	d.out = out
}
