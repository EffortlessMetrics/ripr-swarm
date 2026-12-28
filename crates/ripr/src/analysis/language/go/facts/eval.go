package main

// Expressions, assignment and calls of the bounded evaluator.

import (
	"fmt"
	"go/ast"
	"go/constant"
	"go/token"
	"go/types"
	"hash/fnv"
	"slices"
	"strings"
)

func (in *interp) typeOf(x ast.Expr) types.Type {
	if tv, ok := in.info().Types[x]; ok {
		return tv.Type
	}
	if id, ok := x.(*ast.Ident); ok {
		if o := in.info().ObjectOf(id); o != nil {
			return o.Type()
		}
	}
	return nil
}

// eval evaluates x, observing or replacing it when x is a changed site.
func (in *interp) eval(x ast.Expr, e *env) val {
	if st := in.sites[x]; st != nil {
		var ops map[string]val
		if !in.inOld && in.quiet == 0 {
			ops = in.operands(x, e)
		}
		switch {
		case in.back(st) && st.kind == siteNewCond:
			in.hits++
			return boolV(false)
		case in.back(st):
			in.hits++
			return in.previous(st, e).withT(true)
		case st.kind == siteNewCond:
			v := in.current(st, e, func() val { return in.raw(x, e) })
			in.before = ops
			in.see(st, v, boolV(false), e)
			in.before = nil
			return v
		case st.old != nil:
			differ := in.argsDiffer(x, st.old, e)
			old := in.spec(func() val { return in.previous(st, e) })
			undone := in.undone
			v := in.current(st, e, func() val { return in.raw(x, e) })
			in.asked, in.before, was = differ, ops, undone
			in.see(st, v, old, e)
			in.asked, in.before, was = false, nil, nil
			return v
		default:
			in.see(st, unknown(nil), unknown(nil), e)
		}
	}
	return in.raw(x, e)
}

// current evaluates the new version of a site, and notes that it was reached
// also when it does not return.
func (in *interp) current(st *site, e *env, f func() val) (v val) {
	if c := in.guard(func() ctl { v = f(); return cNext }); c != cNext {
		in.see(st, unknown(nil), unknown(nil), e)
		panic(unwind{c})
	}
	return v
}

// previous evaluates the old version of a site. A constant gets the type that
// its place gives it.
func (in *interp) previous(st *site, e *env) val {
	v := in.raw(st.old, e)
	if v.k == kConst && st.as != nil {
		return fit(v.c, st.as)
	}
	return v
}

func calledFunc(info *types.Info, c *ast.CallExpr) *types.Func {
	fun := ast.Unparen(c.Fun)
	switch x := fun.(type) { // explicit type arguments
	case *ast.IndexExpr:
		fun = ast.Unparen(x.X)
	case *ast.IndexListExpr:
		fun = ast.Unparen(x.X)
	}
	switch x := fun.(type) {
	case *ast.Ident:
		f, _ := info.Uses[x].(*types.Func)
		return f
	case *ast.SelectorExpr:
		f, _ := info.Uses[x.Sel].(*types.Func)
		return f
	}
	return nil
}

// argsDiffer says whether two calls of the same function surely get different
// arguments here.
func (in *interp) argsDiffer(now, old ast.Expr, e *env) bool {
	a, ok1 := ast.Unparen(now).(*ast.CallExpr)
	b, ok2 := ast.Unparen(old).(*ast.CallExpr)
	if !ok1 || !ok2 || len(a.Args) != len(b.Args) {
		return false
	}
	f, g := calledFunc(in.info(), a), calledFunc(in.info(), b)
	if f == nil || f != g || pure(f) {
		return false
	}
	differ := false
	in.spec(func() val {
		for i := range a.Args {
			differ = differ || equal(in.raw(a.Args[i], e), in.raw(b.Args[i], e), true, 8) == no
		}
		return val{}
	})
	return differ
}

func (in *interp) raw(x ast.Expr, e *env) val {
	in.tick()
	info := in.info()
	if tv, ok := info.Types[x]; ok {
		if tv.Value != nil {
			return in.src(fit(tv.Value, tv.Type), x)
		}
		if tv.IsNil() {
			return val{k: kNil}
		}
	}
	t := in.typeOf(x)
	switch x := x.(type) {
	case *ast.ParenExpr:
		return in.eval(x.X, e)
	case *ast.Ident:
		return in.ident(x, e)
	case *ast.FuncLit:
		return val{k: kFunc, t: t, ref: &funcV{lit: x, u: in.fr.u, own: in.fr.own, env: e}}
	case *ast.CompositeLit:
		return in.composite(x, t, e)
	case *ast.UnaryExpr:
		switch x.Op {
		case token.AND:
			if cl, ok := ast.Unparen(x.X).(*ast.CompositeLit); ok {
				return val{k: kPtr, t: t, ref: &cell{in.eval(cl, e)}}
			}
			if c := in.addr(x.X, e); c != nil {
				return val{k: kPtr, t: t, ref: c}
			}
			return val{k: kUnknown, t: t, nn: true}
		case token.ARROW:
			in.effect("receive")
			if v := in.eval(x.X, e); in.tctl > 0 || v.taint {
				in.leak = true // takes a value someone else may wait for
				return unknown(t).withT(true)
			}
			return unknown(t)
		}
		v := in.eval(x.X, e)
		if v.k != kConst {
			return unknown(t).withT(v.taint)
		}
		if x.Op == token.XOR {
			return unknown(t).withT(v.taint)
		}
		if b, ok := t.Underlying().(*types.Basic); ok && b.Info()&types.IsFloat != 0 && x.Op == token.SUB && constant.Sign(v.c) == 0 {
			return unknown(t).withT(v.taint) // constants have no negative zero
		}
		return fit(constant.UnaryOp(x.Op, v.c, 0), t).withT(v.taint)
	case *ast.BinaryExpr:
		return in.binary(x, t, e)
	case *ast.SelectorExpr:
		return in.selector(x, t, e)
	case *ast.StarExpr:
		v := in.eval(x.X, e)
		if v.k == kPtr {
			return v.ref.(*cell).v.withT(v.taint)
		}
		if v.k == kNil {
			panic(unwind{cPanic})
		}
		return unknown(t).withT(v.taint)
	case *ast.IndexExpr:
		return in.index(x, t, e)
	case *ast.IndexListExpr:
		return in.eval(x.X, e)
	case *ast.SliceExpr:
		return in.slice(x, t, e)
	case *ast.TypeAssertExpr:
		v := in.eval(x.X, e)
		h := in.hasType(v, t)
		if tup, ok := t.(*types.Tuple); ok {
			h = in.hasType(v, tup.At(0).Type())
			t = tup.At(0).Type()
			switch h {
			case yes:
				return val{k: kTuple, ref: []val{v, boolV(true).withT(v.taint)}}
			case no:
				return val{k: kTuple, ref: []val{zero(t).withT(v.taint), boolV(false).withT(v.taint)}}
			}
			return val{k: kTuple, ref: []val{unknown(t).withT(v.taint), unknown(types.Typ[types.Bool]).withT(v.taint)}}
		}
		if h == no {
			panic(unwind{cPanic})
		}
		if v.k == kUnknown {
			return unknown(t).withT(v.taint)
		}
		return v
	case *ast.CallExpr:
		return in.call(x, t, e)
	case *ast.KeyValueExpr:
		return in.eval(x.Value, e)
	}
	return unknown(t)
}

func (in *interp) src(v val, x ast.Expr) val { return v }

func (in *interp) ident(x *ast.Ident, e *env) val {
	o := in.info().ObjectOf(x)
	switch o := o.(type) {
	case *types.Var:
		if c := e.get(o); c != nil {
			v := c.v
			if v.src == "" {
				v.src = o.Name()
			}
			return v
		}
		if c := in.global(o); c != nil {
			return c.v
		}
		return unknown(o.Type())
	case *types.Func:
		return val{k: kFunc, t: o.Type(), ref: &funcV{fn: o}}
	case *types.Nil:
		return val{k: kNil}
	case *types.Const:
		return fit(o.Val(), o.Type())
	}
	return unknown(nil)
}

// global returns the cell of a package-level variable, running its
// initialiser the first time it is needed.
func (in *interp) global(o *types.Var) *cell {
	id := varID(o)
	if id == "" {
		return nil
	}
	if c := in.globals[id]; c != nil {
		return c
	}
	n := in.g.vars[id]
	c := &cell{unknown(o.Type())}
	in.globals[id] = c
	if id == "os::var Stdout" {
		c.v = val{k: kHost, t: o.Type(), ref: stdoutV{}}
		return c
	}
	if n == nil {
		c.v.nn = o.Pkg() != nil && in.g.p.list[o.Pkg().Path()] == nil && isErrorIface(o.Type())
		if c.v.nn {
			// A sentinel error of another package: opaque, with an identity.
			c.v = val{k: kErr, t: o.Type(), ref: &errV{msg: unknown(types.Typ[types.String]), sentinel: sentinelName(o.Pkg().Path(), o.Name())}}
		}
		return c
	}
	for _, d := range n.file.Decls {
		gd, ok := d.(*ast.GenDecl)
		if !ok || gd.Tok != token.VAR {
			continue
		}
		for _, sp := range gd.Specs {
			vs := sp.(*ast.ValueSpec)
			for i, name := range vs.Names {
				if v, _ := n.u.info.Defs[name].(*types.Var); v == nil || varID(v) != id {
					continue
				}
				if len(vs.Values) == 0 {
					c.v = zero(o.Type())
					return c
				}
				c.v = unknown(o.Type())
				in.inFrame(&frame{own: n, u: n.u}, func() ctl {
					if vals := in.evalList(vs.Values, len(vs.Names), newEnv(nil)); vals != nil {
						c.v = in.convert(vals[i], o.Type())
					}
					return cNext
				})
				return c
			}
		}
	}
	return c
}

func (in *interp) inFrame(fr *frame, f func() ctl) ctl {
	old, maybe, tctl := in.fr, in.maybe, in.tctl
	in.fr = fr
	c := in.guard(f)
	in.fr, in.maybe, in.tctl = old, maybe, tctl
	return c
}

func (in *interp) evalList(xs []ast.Expr, n int, e *env) []val {
	if len(xs) == 0 {
		return nil
	}
	if len(xs) == 1 && n > 1 {
		v := in.evalMulti(xs[0], e)
		if t, ok := v.ref.([]val); ok && len(t) == n {
			out := make([]val, n)
			for i := range t {
				out[i] = t[i].withT(v.taint)
			}
			return out
		}
		out := make([]val, n)
		tup, _ := in.typeOf(xs[0]).(*types.Tuple)
		for i := range out {
			var t types.Type
			if tup != nil && i < tup.Len() {
				t = tup.At(i).Type()
			}
			out[i] = unknown(t).withT(v.taint)
		}
		return out
	}
	out := make([]val, len(xs))
	for i, x := range xs {
		out[i] = in.eval(x, e)
	}
	return out
}

// evalMulti evaluates the comma-ok forms and multi-value calls.
func (in *interp) evalMulti(x ast.Expr, e *env) val {
	ix, ok := ast.Unparen(x).(*ast.IndexExpr)
	if !ok {
		return in.eval(x, e)
	}
	v := in.eval(ix, e)
	if v.k == kTuple {
		return v
	}
	return val{k: kTuple, ref: []val{v, unknown(types.Typ[types.Bool]).withT(v.taint)}}
}

func (in *interp) convert(v val, t types.Type) val {
	if t == nil {
		return v
	}
	if _, ok := types.Unalias(t).(*types.TypeParam); ok && v.k == kConst && (v.t == nil || !isTyped(v.t)) {
		v.t = t
		return v
	}
	if types.IsInterface(t) {
		if v.k == kUnknown {
			if v.t == nil {
				v.t = t
			}
			if v.t != nil && !types.IsInterface(v.t) {
				v.nn = true
			}
			return v
		}
		if v.k == kNil && v.t != nil && !types.IsInterface(v.t) {
			return val{k: kUnknown, t: v.t, nn: true, taint: v.taint} // typed nil
		}
		if v.k == kConst && v.t != nil {
			v.t = types.Default(v.t)
		}
		return v
	}
	if v.k == kNil {
		v.t = t
		return v
	}
	if v.k == kConst {
		r := fit(v.c, t).withT(v.taint)
		r.src = v.src
		return r
	}
	if v.k == kUnknown || v.k == kStruct || v.k == kSlice || v.k == kMap || v.k == kFunc || v.k == kPtr {
		v.t = t
	}
	return v
}

// put assigns v to c. A struct or array is written part by part, because
// pointers to its fields and slices of it keep referring to the same memory.
func (in *interp) put(c *cell, v val) {
	old, now := parts(c.v), parts(v)
	if len(old) == 0 || v.k == c.v.k && len(old) != len(now) {
		in.set(c, copyVal(v))
		return
	}
	if v.k != c.v.k { // nothing is known about the parts any more
		for _, f := range old {
			in.put(f, unknown(f.v.t).withT(v.taint))
		}
		in.set(c, copyVal(v))
		return
	}
	v = copyVal(v)
	now = parts(v)
	for i, f := range old {
		in.put(f, now[i].v)
	}
	if a, ok := c.v.ref.(*structV); ok {
		b := v.ref.(*structV)
		if a.buf != nil && b.buf != nil {
			in.set(a.buf, b.buf.v)
		} else if a.buf != b.buf {
			in.set(c, v)
			return
		}
	}
	v.ref = c.v.ref
	in.set(c, v)
}

// place is an assignment target whose operands have been evaluated.
type place struct {
	c   *cell
	mv  *mapV
	key val
	nil bool // an entry of a nil map
}

func (in *interp) place(lhs ast.Expr, e *env) place {
	if ix, ok := ast.Unparen(lhs).(*ast.IndexExpr); ok && isMap(in.typeOf(ix.X)) {
		m := in.eval(ix.X, e)
		k := in.eval(ix.Index, e)
		mv, _ := m.ref.(*mapV)
		return place{mv: mv, key: k, nil: m.k == kNil}
	}
	return place{c: in.addr(lhs, e)}
}

// runsCode says whether evaluating the expressions calls a function that may do
// more than give a value.
func runsCode(info *types.Info, xs ...ast.Expr) bool {
	found := false
	for _, x := range xs {
		if x == nil {
			continue
		}
		ast.Inspect(x, func(n ast.Node) bool {
			if c, ok := n.(*ast.CallExpr); ok && !info.Types[c.Fun].IsType() && !info.Types[c.Fun].IsBuiltin() {
				f := calledFunc(info, c)
				found = found || f == nil || !pure(f)
			}
			return !found
		})
	}
	return found
}

// read gives the value at a place, evaluating the expression again only when
// the place is not known.
func (in *interp) read(p place, x ast.Expr, e *env) val {
	switch {
	case p.c != nil:
		return p.c.v
	case p.mv != nil:
		mt := in.typeOf(ast.Unparen(x).(*ast.IndexExpr).X).Underlying().(*types.Map)
		taint := p.key.taint || p.mv.c.v.taint
		if md, ok := p.mv.c.v.ref.(*mapData); ok {
			if k, ok := keyOf(in.convert(p.key, mt.Key())); ok {
				if ent, has := md.m[k]; has {
					return ent[1].withT(taint)
				}
				return zero(mt.Elem()).withT(taint)
			}
		}
		return unknown(mt.Elem()).withT(taint)
	case p.nil:
		return zero(in.typeOf(x)).withT(p.key.taint)
	}
	return in.eval(x, e)
}

func (in *interp) storeAt(p place, v val, lhs ast.Expr, e *env) {
	if p.nil {
		panic(unwind{cPanic})
	}
	if p.mv != nil {
		in.mapSet(p.mv, p.key, v, in.typeOf(ast.Unparen(lhs).(*ast.IndexExpr).X))
		return
	}
	in.store(p.c, v, lhs, e)
}

func (in *interp) store(c *cell, v val, lhs ast.Expr, e *env) {
	if id, ok := lhs.(*ast.Ident); ok && id.Name == "_" {
		return
	}
	if c == nil {
		// The target is not known: whatever it is has changed.
		in.escape(v)
		if v.taint || in.tctl > 0 {
			in.leak = true
		}
		in.blur(lhs, e)
		in.wildWrite(lhs)
		return
	}
	in.put(c, in.convert(v, in.typeOf(lhs)))
	for _, next := range []map[*cell]*cell{in.older, in.newer} {
		for n, o := 0, next[c]; o != nil && n < 64; n, o = n+1, next[o] {
			in.put(o, unknown(o.v.t).withT(v.taint || deepTaint(o.v)))
		}
	}
}

func isMap(t types.Type) bool {
	if t == nil {
		return false
	}
	_, ok := t.Underlying().(*types.Map)
	return ok
}

func (in *interp) mapSet(mv *mapV, k, v val, t types.Type) {
	md, ok := mv.c.v.ref.(*mapData)
	if !ok {
		if v.taint {
			in.set(mv.c, mv.c.v.withT(true))
		}
		return
	}
	if mt, ok := t.Underlying().(*types.Map); ok {
		k, v = in.convert(k, mt.Key()), in.convert(v, mt.Elem())
	}
	ks, ok := keyOf(k)
	if !ok {
		in.set(mv.c, unknown(nil).withT(k.taint || v.taint))
		return
	}
	if in.tctl > 0 {
		v.taint = true
	}
	if md.epoch == in.epoch && md.epoch > 0 {
		work++
		if _, has := md.m[ks]; !has {
			md.keys = append(md.keys, ks)
		}
		md.m[ks] = [2]val{k, copyVal(v)}
		return
	}
	work += len(md.m)
	n := &mapData{keys: append(make([]string, 0, len(md.keys)+1), md.keys...), m: make(map[string][2]val, len(md.m)+1), epoch: in.epoch}
	for a, b := range md.m {
		n.m[a] = b
	}
	if _, has := n.m[ks]; !has {
		n.keys = append(n.keys, ks)
	}
	n.m[ks] = [2]val{k, copyVal(v)}
	in.set(mv.c, val{k: kMap, ref: n, taint: mv.c.v.taint})
}

// blur forgets the variables an unresolvable assignment target starts from.
// wildWrite notes a write whose target is unknown when that target could be
// memory the walk still holds.
func (in *interp) wildWrite(lhs ast.Expr) {
	hit := func(t types.Type) {
		if t != nil && in.dropped[typeKey(t)] {
			in.wild = true
			in.why["write through an unknown reference to "+typeKey(t)] = true
		}
	}
	for x := ast.Unparen(lhs); ; {
		hit(in.typeOf(x))
		switch y := x.(type) {
		case *ast.SelectorExpr:
			x = ast.Unparen(y.X)
			if p, ok := orNil(in.typeOf(x)).Underlying().(*types.Pointer); ok {
				hit(p.Elem())
				return
			}
		case *ast.IndexExpr:
			x = ast.Unparen(y.X)
		default:
			return
		}
	}
}

func (in *interp) blur(lhs ast.Expr, e *env) {
	ast.Inspect(lhs, func(n ast.Node) bool {
		if id, ok := n.(*ast.Ident); ok {
			if o, ok := in.info().ObjectOf(id).(*types.Var); ok {
				if c := e.get(o); c != nil && c.v.ref != nil {
					in.escape(c.v)
				}
			}
		}
		return true
	})
}

func (in *interp) assign(s *ast.AssignStmt, e *env) {
	if s.Tok != token.ASSIGN && s.Tok != token.DEFINE {
		ops := map[token.Token]token.Token{token.ADD_ASSIGN: token.ADD, token.SUB_ASSIGN: token.SUB, token.MUL_ASSIGN: token.MUL,
			token.QUO_ASSIGN: token.QUO, token.REM_ASSIGN: token.REM, token.AND_ASSIGN: token.AND, token.OR_ASSIGN: token.OR,
			token.XOR_ASSIGN: token.XOR, token.SHL_ASSIGN: token.SHL, token.SHR_ASSIGN: token.SHR, token.AND_NOT_ASSIGN: token.AND_NOT}
		p := in.place(s.Lhs[0], e)
		a := in.read(p, s.Lhs[0], e)
		b := in.eval(s.Rhs[0], e)
		in.storeAt(p, in.binop(ops[s.Tok], a, b, in.typeOf(s.Lhs[0])), s.Lhs[0], e)
		return
	}
	isVar := func(x ast.Expr) bool { _, ok := ast.Unparen(x).(*ast.Ident); return ok }
	places := make([]place, len(s.Lhs))
	for i, lhs := range s.Lhs { // calls run from left to right
		if !isVar(lhs) && runsCode(in.info(), lhs) {
			places[i] = in.place(lhs, e)
		}
	}
	vals := in.evalList(s.Rhs, len(s.Lhs), e)
	if len(vals) != len(s.Lhs) {
		in.abortForm("assignment form")
	}
	for i, lhs := range s.Lhs { // operands are read before anything is assigned
		if !isVar(lhs) && !runsCode(in.info(), lhs) {
			places[i] = in.place(lhs, e)
		}
	}
	if len(s.Rhs) > 1 {
		for i := range vals {
			vals[i] = copyVal(vals[i])
		}
	}
	for i, lhs := range s.Lhs {
		if id, ok := lhs.(*ast.Ident); ok && s.Tok == token.DEFINE {
			if o := in.info().Defs[id]; o != nil {
				v := copyVal(in.convert(vals[i], o.Type()))
				if in.tctl > 0 {
					v.taint = true
				}
				e.m[o] = &cell{v}
				continue
			}
			if id.Name == "_" {
				continue
			}
		}
		if isVar(lhs) {
			places[i] = place{c: in.addr(lhs, e)}
		}
		in.storeAt(places[i], vals[i], lhs, e)
	}
}

// addr returns the storage behind an addressable expression, or nil.
func (in *interp) addr(x ast.Expr, e *env) *cell {
	switch x := ast.Unparen(x).(type) {
	case *ast.Ident:
		o, _ := in.info().ObjectOf(x).(*types.Var)
		if o == nil {
			return nil
		}
		if c := e.get(o); c != nil {
			return c
		}
		return in.global(o)
	case *ast.StarExpr:
		v := in.eval(x.X, e)
		if v.k == kPtr {
			return v.ref.(*cell)
		}
		if v.k == kNil {
			panic(unwind{cPanic})
		}
	case *ast.SelectorExpr:
		sel := in.info().Selections[x]
		if sel == nil {
			if o, ok := in.info().Uses[x.Sel].(*types.Var); ok {
				return in.global(o)
			}
			return nil
		}
		if sel.Kind() != types.FieldVal {
			return nil
		}
		base := in.addr(x.X, e)
		if base == nil {
			base = &cell{in.eval(x.X, e)}
			if base.v.k != kPtr && base.v.k != kStruct && base.v.k != kNil {
				return nil
			}
		}
		return in.walk(base, sel.Index())
	case *ast.IndexExpr:
		v := in.eval(x.X, e)
		if v.k == kPtr {
			v = v.ref.(*cell).v
		}
		if v.k == kNil && in.typeOf(x.X) != nil && !isMap(in.typeOf(x.X)) {
			panic(unwind{cPanic})
		}
		if s, ok := v.ref.(*sliceV); ok {
			i, ok := in.eval(x.Index, e).asInt()
			if !ok {
				for j := 0; j < s.len; j++ {
					in.set(s.a[s.off+j], unknown(s.a[s.off+j].v.t))
				}
				return nil
			}
			if i < 0 || i >= s.len {
				panic(unwind{cPanic})
			}
			return s.a[s.off+i]
		}
	}
	return nil
}

func (in *interp) walk(c *cell, path []int) *cell {
	for _, i := range path {
		v := c.v
		if v.k == kT {
			return c // the methods of what it embeds are its own
		}
		if v.k == kPtr {
			v = v.ref.(*cell).v
		}
		if v.k == kNil {
			panic(unwind{cPanic})
		}
		s, ok := v.ref.(*structV)
		if !ok || i >= len(s.f) {
			return nil
		}
		c = s.f[i]
	}
	return c
}

func (in *interp) selector(x *ast.SelectorExpr, t types.Type, e *env) val {
	sel := in.info().Selections[x]
	if sel == nil {
		return in.ident(x.Sel, e)
	}
	switch sel.Kind() {
	case types.FieldVal:
		if c := in.addr(x, e); c != nil {
			v := c.v
			if v.src == "" || v.k == kConst {
				v.src = x.Sel.Name
			}
			return v
		}
		base := in.eval(x.X, e)
		return unknown(t).withT(base.taint)
	case types.MethodVal:
		r := in.receiver(x, sel, e)
		return val{k: kFunc, t: t, ref: &funcV{fn: sel.Obj().(*types.Func), recv: &r}, taint: r.taint}
	}
	f := sel.Obj().(*types.Func)
	if len(sel.Index()) > 1 || !types.Identical(sel.Recv(), f.Type().(*types.Signature).Recv().Type()) {
		return val{k: kUnknown, t: t, nn: true} // the receiver is adapted first
	}
	return val{k: kFunc, t: t, ref: &funcV{fn: f}, nn: true}
}

// receiver evaluates the receiver a method selection passes.
func (in *interp) receiver(x *ast.SelectorExpr, sel *types.Selection, e *env) val {
	f := sel.Obj().(*types.Func)
	sig := f.Type().(*types.Signature)
	path := sel.Index()[:len(sel.Index())-1]
	_, wantPtr := types.Unalias(sig.Recv().Type()).(*types.Pointer)
	base := in.addr(x.X, e)
	if base == nil {
		base = &cell{in.eval(x.X, e)}
	}
	if len(path) > 0 {
		b := in.walk(base, path)
		if b == nil {
			return unknown(sig.Recv().Type()).withT(base.v.taint)
		}
		base = b
	}
	v := base.v
	switch {
	case types.IsInterface(sig.Recv().Type()):
		return v
	case wantPtr && v.k != kPtr && v.k != kNil && v.k != kUnknown && v.k != kErr && v.k != kT && v.k != kHost:
		return val{k: kPtr, t: types.NewPointer(v.t), ref: base, taint: v.taint}
	case wantPtr && v.k == kUnknown:
		if _, isPtr := types.Unalias(orNil(v.t)).(*types.Pointer); !isPtr && v.t != nil && !types.IsInterface(v.t) {
			return val{k: kPtr, t: types.NewPointer(v.t), ref: base, taint: v.taint}
		}
	case !wantPtr && v.k == kPtr:
		return copyVal(v.ref.(*cell).v)
	case !wantPtr && v.k == kNil && v.t != nil:
		if _, isPtr := types.Unalias(v.t).(*types.Pointer); isPtr {
			panic(unwind{cPanic})
		}
	}
	return copyVal(v)
}

func orNil(t types.Type) types.Type {
	if t == nil {
		return types.Typ[types.UntypedNil]
	}
	return t
}

func (in *interp) index(x *ast.IndexExpr, t types.Type, e *env) val {
	if tv, ok := in.info().Types[x.Index]; ok && tv.IsType() {
		return in.eval(x.X, e) // generic instantiation
	}
	v := in.eval(x.X, e)
	i := in.eval(x.Index, e)
	taint := v.taint || i.taint
	var tup *types.Tuple
	if tt, ok := t.(*types.Tuple); ok {
		tup = tt
		t = tt.At(0).Type()
	}
	pair := func(a val, ok tri) val {
		if tup == nil {
			return a
		}
		return val{k: kTuple, ref: []val{a, triVal(ok, taint)}}
	}
	if v.k == kPtr {
		v = v.ref.(*cell).v
	}
	switch r := v.ref.(type) {
	case *sliceV:
		if n, ok := i.asInt(); ok {
			if n < 0 || n >= r.len {
				panic(unwind{cPanic})
			}
			return r.a[r.off+n].v.withT(taint)
		}
	case *mapV:
		mt, ok := in.typeOf(x.X).Underlying().(*types.Map)
		md, ok2 := r.c.v.ref.(*mapData)
		if ok && ok2 {
			if k, ok := keyOf(in.convert(i, mt.Key())); ok {
				if ent, has := md.m[k]; has {
					return pair(ent[1].withT(taint), yes)
				}
				return pair(zero(mt.Elem()).withT(taint), no)
			}
		}
		taint = taint || r.c.v.taint
	}
	if v.k == kNil && isMap(v.t) {
		return pair(zero(t).withT(taint), no)
	}
	if v.k == kNil && in.typeOf(x.X) != nil && !isMap(in.typeOf(x.X)) {
		panic(unwind{cPanic}) // any index is out of range
	}
	if s, ok := v.asStr(); ok {
		if n, ok := i.asInt(); ok {
			if n < 0 || n >= len(s) {
				panic(unwind{cPanic})
			}
			return constV(constant.MakeInt64(int64(s[n])), t).withT(taint)
		}
	}
	return pair(unknown(t).withT(taint), maybe)
}

func (in *interp) slice(x *ast.SliceExpr, t types.Type, e *env) val {
	v := in.eval(x.X, e)
	if v.k == kPtr {
		v = v.ref.(*cell).v
	}
	taint := v.taint
	at := func(b ast.Expr, def int) (int, bool) {
		if b == nil {
			return def, true
		}
		i := in.eval(b, e)
		taint = taint || i.taint
		return i.asInt()
	}
	if s, ok := v.asStr(); ok {
		lo, ok1 := at(x.Low, 0)
		hi, ok2 := at(x.High, len(s))
		if ok1 && ok2 {
			if lo < 0 || hi > len(s) || lo > hi {
				panic(unwind{cPanic})
			}
			return constV(constant.MakeString(s[lo:hi]), t).withT(taint)
		}
		return unknown(t).withT(taint)
	}
	if v.k == kNil {
		for _, b := range []ast.Expr{x.Low, x.High, x.Max} {
			if n, ok := at(b, 0); ok && n != 0 {
				panic(unwind{cPanic})
			}
		}
		return v.withT(taint)
	}
	if s, ok := v.ref.(*sliceV); ok {
		lo, ok1 := at(x.Low, 0)
		hi, ok2 := at(x.High, s.len)
		end, ok3 := at(x.Max, s.cap)
		if ok1 && ok2 && ok3 {
			if lo < 0 || lo > hi || hi > end && x.Max != nil || max(hi, end) > s.cap && !s.spare {
				panic(unwind{cPanic})
			}
			if s.off+max(hi, end) > len(s.a) {
				return unknown(t).withT(taint)
			}
			return val{k: kSlice, t: t, taint: taint, ref: &sliceV{a: s.a, off: s.off + lo, len: hi - lo, cap: end - lo, spare: s.spare && x.Max == nil}}
		}
	}
	return unknown(t).withT(taint)
}

func (in *interp) binary(x *ast.BinaryExpr, t types.Type, e *env) val {
	a := in.eval(x.X, e)
	if x.Op == token.LAND || x.Op == token.LOR {
		if b, ok := a.asBool(); ok {
			if b == (x.Op == token.LOR) {
				return a
			}
			return in.eval(x.Y, e).withT(a.taint)
		}
		// The right side may not run; its value still helps.
		var b val
		in.branch(a.taint, func() ctl { in.refine(x.X, x.Op == token.LAND, e); b = in.eval(x.Y, e); return cNext }, func() ctl { return cNext })
		if r, ok := b.asBool(); ok && r == (x.Op == token.LOR) {
			return b.withT(a.taint)
		}
		return unknown(t).withT(a.taint || b.taint)
	}
	b := in.eval(x.Y, e)
	return in.binop(x.Op, a, b, t)
}

func (in *interp) binop(op token.Token, a, b val, t types.Type) val {
	taint := a.taint || b.taint
	switch op {
	case token.EQL, token.NEQ:
		r := equal(a, b, false, 8)
		if op == token.NEQ {
			r = -r
		}
		if a.k == kErr || b.k == kErr || isNil(a) == yes || isNil(b) == yes {
			// Whether something is nil does not reveal which value it is.
			return triVal(r, taint)
		}
		return triVal(r, taint || deepTaint(a) || deepTaint(b))
	}
	if a.k != kConst || b.k != kConst {
		return unknown(t).withT(taint)
	}
	switch op {
	case token.LSS, token.LEQ, token.GTR, token.GEQ:
		if a.c.Kind() == constant.Float || b.c.Kind() == constant.Float {
			f, _ := constant.Float64Val(constant.ToFloat(a.c))
			g, _ := constant.Float64Val(constant.ToFloat(b.c))
			return boolV(constant.Compare(constant.MakeFloat64(f), op, constant.MakeFloat64(g))).withT(taint)
		}
		if a.c.Kind() != b.c.Kind() {
			return unknown(t).withT(taint)
		}
		return boolV(constant.Compare(a.c, op, b.c)).withT(taint)
	case token.SHL, token.SHR:
		if constant.Sign(b.c) < 0 {
			panic(unwind{cPanic})
		}
		n, ok := constant.Uint64Val(constant.ToInt(b.c))
		if !ok || n > 128 || a.c.Kind() != constant.Int {
			return unknown(t).withT(taint)
		}
		return fit(constant.Shift(a.c, op, uint(n)), t).withT(taint)
	}
	if t == nil {
		t = a.t
	}
	if a.c.Kind() == constant.String || b.c.Kind() == constant.String {
		if op != token.ADD || a.c.Kind() != b.c.Kind() {
			return unknown(t).withT(taint)
		}
		if len(constant.StringVal(a.c))+len(constant.StringVal(b.c)) > 1<<16 {
			return unknown(t).withT(taint)
		}
		return constV(constant.BinaryOp(a.c, op, b.c), t).withT(taint)
	}
	bt, _ := t.Underlying().(*types.Basic)
	if bt == nil {
		return unknown(t).withT(taint)
	}
	if op == token.QUO || op == token.REM {
		if constant.Sign(b.c) == 0 {
			if bt.Info()&types.IsInteger != 0 {
				panic(unwind{cPanic})
			}
			return unknown(t).withT(taint)
		}
		if op == token.QUO && bt.Info()&types.IsInteger != 0 {
			op = token.QUO_ASSIGN
		}
	}
	if a.c.Kind() == constant.Bool {
		return unknown(t).withT(taint)
	}
	if bt.Info()&types.IsFloat != 0 && (op == token.MUL || op == token.QUO) && constant.Sign(a.c)*constant.Sign(b.c) == 0 &&
		constant.Sign(a.c)+constant.Sign(b.c) < 0 {
		return unknown(t).withT(taint) // constants have no negative zero
	}
	return fit(constant.BinaryOp(a.c, op, b.c), t).withT(taint)
}

func (in *interp) composite(x *ast.CompositeLit, t types.Type, e *env) val {
	if t == nil {
		return unknown(nil)
	}
	var ptr types.Type
	if p, ok := types.Unalias(t).(*types.Pointer); ok { // elided &T{...}
		ptr, t = t, p.Elem()
	}
	wrap := func(v val) val {
		if ptr != nil {
			return val{k: kPtr, t: ptr, ref: &cell{v}}
		}
		return v
	}
	switch u := t.Underlying().(type) {
	case *types.Struct:
		v := zero(t)
		s := v.ref.(*structV)
		for i, el := range x.Elts {
			at := i
			vx := el
			if kv, ok := el.(*ast.KeyValueExpr); ok {
				vx = kv.Value
				at = -1
				for j := 0; j < u.NumFields(); j++ {
					if u.Field(j).Name() == kv.Key.(*ast.Ident).Name {
						at = j
					}
				}
			}
			if at < 0 || at >= len(s.f) {
				continue
			}
			f := copyVal(in.convert(in.eval(vx, e), u.Field(at).Type()))
			f.src = u.Field(at).Name()
			s.f[at].v = f
		}
		return wrap(v)
	case *types.Slice, *types.Array:
		var el types.Type
		n := 0
		if sl, ok := u.(*types.Slice); ok {
			el = sl.Elem()
		} else {
			el = u.(*types.Array).Elem()
			n = int(u.(*types.Array).Len())
		}
		s := &sliceV{}
		at := 0
		for _, y := range x.Elts {
			if kv, ok := y.(*ast.KeyValueExpr); ok {
				i, ok := in.eval(kv.Key, e).asInt()
				if !ok || i > 4096 {
					return wrap(unknown(t))
				}
				at, y = i, kv.Value
			}
			for len(s.a) <= at {
				s.a = append(s.a, &cell{zero(el)})
			}
			s.a[at].v = copyVal(in.convert(in.eval(y, e), el))
			at++
		}
		if n > 4096 {
			return wrap(unknown(t))
		}
		for len(s.a) < n {
			s.a = append(s.a, &cell{zero(el)})
		}
		s.len, s.cap = len(s.a), len(s.a)
		return wrap(val{k: kSlice, t: t, ref: s})
	case *types.Map:
		mv := &mapV{&cell{val{k: kMap, ref: &mapData{m: map[string][2]val{}}}}}
		for _, y := range x.Elts {
			kv := y.(*ast.KeyValueExpr)
			in.mapSet(mv, in.eval(kv.Key, e), in.eval(kv.Value, e), t)
		}
		return wrap(val{k: kMap, t: t, ref: mv})
	}
	return unknown(t)
}

// callee is a resolved call target.
type callee struct {
	fn   *types.Func
	f    *funcV
	recv *val
	bi   string
	conv types.Type
	sig  *types.Signature
	any  val
}

func (in *interp) prepare(x *ast.CallExpr, e *env) (callee, []val) {
	var c callee
	fun := ast.Unparen(x.Fun)
	if tv, ok := in.info().Types[fun]; ok {
		if tv.IsType() {
			return callee{conv: tv.Type}, []val{in.eval(x.Args[0], e)}
		}
		if s, ok := tv.Type.Underlying().(*types.Signature); ok {
			c.sig = s
		}
	}
	base := fun
	if ix, ok := base.(*ast.IndexExpr); ok {
		if tv, ok := in.info().Types[ix.Index]; ok && tv.IsType() {
			base = ast.Unparen(ix.X)
		}
	}
	if ix, ok := base.(*ast.IndexListExpr); ok {
		base = ast.Unparen(ix.X)
	}
	switch f := base.(type) {
	case *ast.Ident:
		switch o := in.info().ObjectOf(f).(type) {
		case *types.Builtin:
			c.bi = o.Name()
		case *types.Func:
			c.fn = o
		}
	case *ast.SelectorExpr:
		if sel := in.info().Selections[f]; sel != nil {
			if sel.Kind() == types.MethodVal {
				r := in.receiver(f, sel, e)
				c.fn, c.recv = sel.Obj().(*types.Func), &r
			}
		} else if o, ok := in.info().Uses[f.Sel].(*types.Func); ok {
			c.fn = o
		} else if b, ok := in.info().Uses[f.Sel].(*types.Builtin); ok {
			c.bi = b.Name()
		}
	}
	if c.fn == nil && c.bi == "" {
		v := in.eval(fun, e)
		c.any = v
		if fv, ok := v.ref.(*funcV); ok {
			c.f = fv
			if fv.fn != nil {
				c.fn, c.recv = fv.fn, fv.recv
			}
		}
	}
	var args []val
	if c.bi != "" {
		for i, a := range x.Args {
			if tv, ok := in.info().Types[a]; ok && tv.IsType() {
				args = append(args, unknown(tv.Type))
				continue
			}
			if c.bi == "recover" {
				break
			}
			v := in.eval(a, e)
			_ = i
			args = append(args, v)
		}
		return c, args
	}
	if len(x.Args) == 1 && c.sig != nil && (c.sig.Params().Len() > 1 || c.sig.Variadic()) {
		if tup, ok := in.typeOf(x.Args[0]).(*types.Tuple); ok {
			args = in.evalList(x.Args, tup.Len(), e)
		}
	}
	if args == nil {
		for _, a := range x.Args {
			args = append(args, copyVal(in.eval(a, e)))
		}
	}
	if c.sig == nil {
		return c, args
	}
	ps := c.sig.Params()
	if c.sig.Variadic() && !x.Ellipsis.IsValid() {
		n := ps.Len() - 1
		st := ps.At(n).Type()
		if sl, ok := st.Underlying().(*types.Slice); ok && len(args) >= n {
			rest := &sliceV{}
			for _, a := range args[n:] {
				rest.a = append(rest.a, &cell{in.convert(a, sl.Elem())})
			}
			rest.len, rest.cap = len(rest.a), len(rest.a)
			v := val{k: kSlice, t: st, ref: rest}
			if rest.len == 0 {
				v = val{k: kNil, t: st}
			}
			args = append(append([]val{}, args[:n]...), v)
		}
	}
	for i := range args {
		if i < ps.Len() {
			args[i] = in.convert(args[i], ps.At(i).Type())
		}
	}
	return c, args
}

func (in *interp) call(x *ast.CallExpr, t types.Type, e *env) val {
	c, args := in.prepare(x, e)
	v := in.apply(c, args, x, e)
	if v.t == nil && v.k == kUnknown {
		v.t = t
	}
	return v
}

func tuple(rs []val) val {
	switch len(rs) {
	case 0:
		return val{k: kTuple, ref: []val{}}
	case 1:
		return rs[0]
	}
	return val{k: kTuple, ref: rs}
}

func (in *interp) apply(c callee, args []val, x *ast.CallExpr, e *env) val {
	dynamic := c.any.taint
	if c.fn != nil && c.recv != nil && c.recv.taint {
		sig, ok := c.fn.Type().(*types.Signature)
		dynamic = dynamic || ok && sig.Recv() != nil && types.IsInterface(sig.Recv().Type())
	}
	return in.chosen(dynamic, func() val { return in.applyTo(c, args, x, e) })
}

// chosen makes a call whose target may depend on the change. Everything the
// target does and returns then depends on it too, also when it is unknown.
func (in *interp) chosen(depends bool, call func() val) val {
	if !depends {
		return call()
	}
	in.tctl++
	v := call()
	in.tctl--
	if rs, ok := v.ref.([]val); ok && v.k == kTuple {
		out := make([]val, len(rs))
		for i, r := range rs {
			out[i] = r.withT(true)
		}
		v.ref = out
		return v
	}
	return v.withT(true)
}

func (in *interp) applyTo(c callee, args []val, x *ast.CallExpr, e *env) val {
	t := in.typeOf(x)
	switch {
	case c.conv != nil:
		return in.conversion(args[0], c.conv)
	case c.bi != "":
		return in.builtin(c.bi, args, x, t, e)
	case c.f != nil && c.f.lit != nil:
		return tuple(in.invoke(c.f.own, c.f.u, c.f.lit.Type, nil, c.f.lit.Body, c.f.env, nil, args, c.sig))
	case c.fn == nil:
		if c.any.k == kNil {
			panic(unwind{cPanic})
		}
		if c.sig != nil {
			in.lostSig[sigKey(c.sig)] = true
			in.why["unknown function value "+sigKey(c.sig)] = true
		}
		if c.sig == nil {
			in.wild = true // a call of something that did not type-check
			in.why["a call that did not type-check"] = true
		}
		in.callName = ""
		return in.opaque(args, c.any.taint, t, true)
	}
	fn := c.fn
	if sig, ok := fn.Type().(*types.Signature); ok && sig.Recv() != nil && types.IsInterface(sig.Recv().Type()) {
		r := c.recv
		if r != nil && r.k == kNil {
			panic(unwind{cPanic})
		}
		if r != nil && r.k == kErr {
			if fn.Name() == "Error" {
				return r.ref.(*errV).msg.withT(r.taint)
			}
		}
		if r != nil && r.k == kHost && fn.Name() == "Value" && len(args) == 1 {
			if v, ok := ctxValue(*r, args[0]); ok {
				return v
			}
		}
		resolved := false
		if r != nil && r.t != nil && !types.IsInterface(r.t) {
			obj, path, _ := types.LookupFieldOrMethod(r.t, true, fn.Pkg(), fn.Name())
			if m, ok := obj.(*types.Func); ok {
				rv := *r
				if len(path) > 1 {
					if b := in.walk(&cell{rv}, path[:len(path)-1]); b != nil {
						rv = b.v
						if _, p := m.Type().(*types.Signature).Recv().Type().(*types.Pointer); p && rv.k != kPtr && rv.k != kNil && rv.k != kT {
							rv = val{k: kPtr, t: types.NewPointer(rv.t), ref: b}
						}
					} else {
						rv = unknown(m.Type().(*types.Signature).Recv().Type())
					}
				} else if _, p := m.Type().(*types.Signature).Recv().Type().(*types.Pointer); !p && rv.k == kPtr {
					rv = copyVal(rv.ref.(*cell).v)
				}
				if msig, ok := m.Type().(*types.Signature); ok && types.IsInterface(msig.Recv().Type()) {
					c := callee{fn: m, recv: &rv, sig: c.sig}
					return in.apply(c, args, x, e)
				}
				fn, c.recv, resolved = m, &rv, true
			}
		}
		if !resolved {
			if fv := in.failCall(fn, c.recv, args); fv {
				return val{k: kTuple, ref: []val{}}
			}
			in.lostDyn[fn.Name()] = true
			in.why["unknown receiver for "+fn.FullName()] = true
			in.callName = fn.FullName()
			taint := r != nil && deepTaint(*r)
			if r != nil {
				args = append(args, *r)
			}
			return in.opaque(args, taint, t, true)
		}
	}
	id := funcID(fn)
	in.callName, in.callExpr, in.callEnv = fn.FullName(), x, e
	if in.callName == "(*testing.M).Run" {
		in.ran, in.exits = true, in.exits || in.mayPass(x)
		panic(unwind{cStop})
	}
	if v, ok := in.native(fn, c.recv, args, t); ok {
		return v
	}
	if n := in.g.fns[id]; n != nil && n.decl.Body != nil {
		var recv *val
		if n.decl.Recv != nil {
			if c.recv != nil {
				recv = c.recv
			} else if len(args) > 0 { // method expression
				recv, args = &args[0], args[1:]
			}
		}
		return tuple(in.invoke(n, n.u, n.decl.Type, n.decl.Recv, n.decl.Body, nil, recv, args, fn.Type().(*types.Signature)))
	}
	if n := in.g.fns[id]; n != nil { // assembly or linkname
		in.lose(id, "code outside Go source")
		return in.opaque(args, false, t, true)
	}
	taint := false
	in.callName = fn.FullName()
	if strings.HasPrefix(in.callName, "(reflect.Value).") {
		switch fn.Name() {
		case "Call", "CallSlice", "Method", "MethodByName", "Interface":
			in.releaseReflected()
		}
	}
	if c.recv != nil {
		taint = deepTaint(*c.recv)
		args = append(args, *c.recv)
	}
	return in.opaque(args, taint, t, !pure(fn))
}

// mayPass says whether the test program may succeed although a test fails, or
// end without running them: a function around this call of m.Run may already
// have returned, or what follows the call gives the exit code 0.
func (in *interp) mayPass(run *ast.CallExpr) bool {
	for fr := in.fr; fr != nil; fr = fr.up {
		for _, r := range fr.may {
			if len(r) != 1 {
				return true
			}
			if code, ok := r[0].asInt(); !ok || code == 0 {
				return true
			}
		}
		from, deferred := token.NoPos, token.NoPos
		ignored, computed, zero := false, false, false
		if fr == in.fr {
			from = run.End()
		}
		ast.Inspect(fr.own.decl, func(n ast.Node) bool {
			var codes []ast.Expr
			switch n := n.(type) {
			case *ast.DeferStmt:
				deferred = n.End()
			case *ast.ExprStmt:
				ignored = ignored || n.X == ast.Expr(run)
			case *ast.AssignStmt:
				if id, ok := n.Lhs[0].(*ast.Ident); ok && id.Name == "_" && n.Rhs[0] == ast.Expr(run) {
					ignored = true
				}
			case *ast.CallExpr:
				if f := calledFunc(fr.u.info, n); f != nil && f.FullName() == "os.Exit" {
					codes = n.Args
				}
			case *ast.ReturnStmt:
				codes = n.Results
			}
			for _, x := range codes {
				if n.Pos() > from || n.Pos() < deferred {
					v := fr.u.info.Types[x].Value
					computed = computed || v == nil
					zero = zero || v != nil && v.Kind() == constant.Int && constant.Sign(v) == 0
				}
			}
			return true
		})
		if zero || ignored && computed {
			return true
		}
	}
	return false
}

// callFunc runs a function value that a modelled library call invokes.
func (in *interp) callFunc(f val, args ...val) (v val, ok bool) {
	v = in.chosen(f.taint, func() (r val) {
		r, ok = in.callFuncTo(f, args)
		return r
	})
	in.answered = in.answered || deepTaint(v)
	return v, ok
}

func (in *interp) callFuncTo(f val, args []val) (val, bool) {
	fv, ok := f.ref.(*funcV)
	if !ok {
		return val{}, false
	}
	sig, _ := orNil(f.t).Underlying().(*types.Signature)
	if fv.lit != nil {
		if sig == nil {
			sig, _ = fv.u.info.Types[fv.lit].Type.(*types.Signature)
		}
		if sig == nil {
			return val{}, false
		}
		return tuple(in.invoke(fv.own, fv.u, fv.lit.Type, nil, fv.lit.Body, fv.env, nil, args, sig)), true
	}
	return in.callMethod(fv.fn, fv.recv, args)
}

func (in *interp) callMethod(f *types.Func, recv *val, args []val) (val, bool) {
	sig := f.Type().(*types.Signature)
	if n := in.g.fns[funcID(f)]; n != nil && n.decl.Body != nil {
		v := tuple(in.invoke(n, n.u, n.decl.Type, n.decl.Recv, n.decl.Body, nil, recv, args, sig))
		in.answered = in.answered || deepTaint(v)
		return v, true
	}
	var t types.Type = sig.Results()
	if sig.Results().Len() == 1 {
		t = sig.Results().At(0).Type()
	}
	return in.native(f, recv, args, t)
}

// method finds a method declared in the program, so that fmt can render a value the way fmt does when it has an Error or String
// method declared in the program.
func (in *interp) method(v val, name string) (*types.Func, *val) {
	if v.t == nil || types.IsInterface(v.t) || v.k == kUnknown || v.k == kNil {
		return nil, nil
	}
	obj, path, _ := types.LookupFieldOrMethod(v.t, false, nil, name)
	m, ok := obj.(*types.Func)
	if !ok || len(path) != 1 || in.g.fns[funcID(m)] == nil {
		return nil, nil
	}
	if _, p := m.Type().(*types.Signature).Recv().Type().(*types.Pointer); !p && v.k == kPtr {
		v = copyVal(v.ref.(*cell).v)
	}
	return m, &v
}

// sigKey identifies a function type. Types that mention a type parameter share
// one key, because an instance of them can have any signature.
func sigKey(s *types.Signature) string {
	if generic(s, map[types.Type]bool{}) {
		return "*"
	}
	return typeKey(s)
}

// typeKey writes a type without parameter names, which do not affect identity.
func typeKey(t types.Type) string {
	list := func(p *types.Tuple) string {
		var xs []string
		for i := 0; i < p.Len(); i++ {
			xs = append(xs, typeKey(p.At(i).Type()))
		}
		return "(" + strings.Join(xs, ",") + ")"
	}
	switch u := types.Unalias(t).(type) {
	case *types.Signature:
		k := "func" + list(u.Params()) + list(u.Results())
		if u.Variadic() {
			k += "..."
		}
		return k
	case *types.Slice:
		return "[]" + typeKey(u.Elem())
	case *types.Array:
		return fmt.Sprintf("[%d]", u.Len()) + typeKey(u.Elem())
	case *types.Pointer:
		return "*" + typeKey(u.Elem())
	case *types.Chan:
		return fmt.Sprintf("chan%d ", u.Dir()) + typeKey(u.Elem())
	case *types.Map:
		return "map[" + typeKey(u.Key()) + "]" + typeKey(u.Elem())
	case *types.Interface:
		if u.NumMethods() == 0 {
			return "any"
		}
	}
	return types.TypeString(t, func(p *types.Package) string { return p.Path() })
}

func generic(t types.Type, seen map[types.Type]bool) bool {
	if t == nil || seen[t] {
		return false
	}
	seen[t] = true
	switch u := types.Unalias(t).(type) {
	case *types.TypeParam:
		return true
	case *types.Named:
		for i := 0; i < u.TypeArgs().Len(); i++ {
			if generic(u.TypeArgs().At(i), seen) {
				return true
			}
		}
	case *types.Pointer:
		return generic(u.Elem(), seen)
	case *types.Slice:
		return generic(u.Elem(), seen)
	case *types.Array:
		return generic(u.Elem(), seen)
	case *types.Chan:
		return generic(u.Elem(), seen)
	case *types.Map:
		return generic(u.Key(), seen) || generic(u.Elem(), seen)
	case *types.Signature:
		return generic(u.Params(), seen) || generic(u.Results(), seen)
	case *types.Tuple:
		for i := 0; i < u.Len(); i++ {
			if generic(u.At(i).Type(), seen) {
				return true
			}
		}
	}
	return false
}

// opaque is a call whose body is not modelled.
func (in *interp) opaque(args []val, taint bool, t types.Type, effects bool) val {
	for _, a := range args {
		if deepTaint(a) {
			taint = true
		}
	}
	if effects {
		in.effect(in.callName + constants(args))
		if taint || in.tctl > 0 {
			in.leak = true
		}
		for _, a := range args {
			in.escape(a)
		}
		// Memory handed out earlier may have been kept, and may change in any
		// later call.
		work += len(in.escaped)
		for c := range in.escaped {
			if c.v.k != kUnknown && c.v.k != kStruct {
				in.set(c, unknown(c.v.t).withT(deepTaint(c.v)))
			}
		}
	}
	if tup, ok := t.(*types.Tuple); ok {
		if tup.Len() == 0 {
			return val{k: kTuple, ref: []val{}}
		}
		rs := make([]val, tup.Len())
		for i := range rs {
			rs[i] = unknown(tup.At(i).Type()).withT(taint)
		}
		return val{k: kTuple, ref: rs}
	}
	return unknown(t).withT(taint)
}

// constants spells the constants among the arguments of a call.
func constants(args []val) string {
	var out strings.Builder
	for _, a := range args {
		if a.k == kConst {
			out.WriteString(" " + a.c.ExactString())
		} else if s, ok := a.ref.(*sliceV); ok {
			for _, c := range s.a[s.off : s.off+s.len] {
				if x := c.v; x.k == kConst {
					out.WriteString(" " + x.c.ExactString())
				}
			}
		}
	}
	return out.String()
}

// effect notes something done outside the values the walk keeps. A walk with
// the old behaviour that does other things may be told apart by what they do.
func (in *interp) effect(what string) {
	if in.quiet > 0 {
		return
	}
	h := fnv.New64a()
	fmt.Fprint(h, in.effects, what)
	in.effects = h.Sum64()
}

// escape hands a value to code the evaluator cannot see: what it points to
// may change, and functions in it may be called with anything.
func (in *interp) escape(v val) {
	name := in.callName
	defer func() { in.callName = name }()
	in.calls, in.bounded = callbacks(name)
	defer func() { in.calls, in.bounded = nil, false }()
	if name == "reflect.ValueOf" {
		in.reflected = append(in.reflected, v)
	}
	seen := map[any]bool{}
	if strings.Contains(name, "nmarshal") || strings.Contains(name, "Decode") || strings.Contains(name, "Scan") {
		in.escapeType(v.t, map[types.Type]bool{}) // a decoder makes the parts it fills in
	}
	var walk func(v val, top bool, depth int)
	walk = func(v val, top bool, depth int) {
		work++
		if depth > 8 || (v.ref != nil && comparableRef(v.ref) && seen[v.ref]) {
			return
		}
		if v.ref != nil && comparableRef(v.ref) {
			seen[v.ref] = true
		}
		if v.k != kNil {
			if n := namedOf(orNil(v.t)); n != nil && n.Obj().Pkg() != nil && in.g.p.list[n.Obj().Pkg().Path()] != nil {
				in.loseType(n)
			}
		}
		if v.k == kUnknown || v.k == kHost {
			in.escapeType(v.t, map[types.Type]bool{})
		}
		switch r := v.ref.(type) {
		case stdoutV:
			in.set(in.stdout, unknown(types.Typ[types.String]).withT(in.stdout.v.taint))
		case *encV:
			walk(r.w, false, depth+1)
		case *ctxV:
			walk(r.up, false, depth+1)
			walk(r.v, false, depth+1)
		case *funcV:
			if !in.bounded {
				in.loseFunc(v)
				in.calls, in.bounded = callbacks(name)
			}
		case *cell:
			walk(r.v, false, depth+1)
			if _, ok := r.v.ref.(*structV); !ok || namedOf(orNil(r.v.t)) == nil {
				in.escaped[r] = true
				in.set(r, unknown(r.v.t).withT(r.v.taint))
			}
		case *structV:
			for _, c := range r.f {
				walk(c.v, false, depth+1)
				if !top {
					in.escaped[c] = true
					in.set(c, unknown(c.v.t).withT(deepTaint(c.v)))
				}
			}
			if r.buf != nil && !top {
				in.set(r.buf, unknown(types.Typ[types.String]).withT(r.buf.v.taint))
			}
		case *sliceV:
			for i := 0; i < r.len; i++ {
				c := r.a[r.off+i]
				walk(c.v, false, depth+1)
				in.escaped[c] = true
				in.set(c, unknown(c.v.t).withT(deepTaint(c.v)))
			}
		case *mapV:
			if md, ok := r.c.v.ref.(*mapData); ok {
				for _, k := range md.keys {
					walk(md.m[k][0], false, depth+1)
					walk(md.m[k][1], false, depth+1)
				}
			}
			in.escaped[r.c] = true
			in.set(r.c, unknown(nil).withT(r.c.v.taint))
		}
	}
	walk(v, true, 0)
}

// escapeType accounts for functions and methods that unseen code can find
// inside a value about which only the type is known.
func (in *interp) escapeType(t types.Type, seen map[types.Type]bool) {
	if t == nil || seen[t] {
		return
	}
	seen[t] = true
	if n := namedOf(t); n != nil && n.Obj().Pkg() != nil && in.g.p.list[n.Obj().Pkg().Path()] != nil {
		in.loseType(n)
	}
	if n := namedOf(t); n != nil && n.Obj().Pkg() != nil && n.Obj().Pkg().Path() == "reflect" {
		in.releaseReflected()
	}
	switch u := t.Underlying().(type) {
	case *types.Signature:
		if !in.bounded {
			in.lostSig[sigKey(u)] = true
		}
	case *types.Interface:
		if in.bounded {
			for _, m := range in.calls {
				in.lostDyn[m] = true
			}
			return
		}
		if u.NumMethods() == 0 {
			for _, m := range []string{"String", "Error", "Format", "GoString", "MarshalJSON", "MarshalText", "UnmarshalJSON", "UnmarshalText"} {
				in.lostDyn[m] = true
			}
		}
		for i := 0; i < u.NumMethods(); i++ {
			in.lostDyn[u.Method(i).Name()] = true
		}
	case *types.Pointer:
		in.escapeType(u.Elem(), seen)
	case *types.Slice:
		in.escapeType(u.Elem(), seen)
	case *types.Array:
		in.escapeType(u.Elem(), seen)
	case *types.Chan:
		in.escapeType(u.Elem(), seen)
	case *types.Map:
		in.escapeType(u.Key(), seen)
		in.escapeType(u.Elem(), seen)
	case *types.Struct:
		for i := 0; i < u.NumFields(); i++ {
			in.escapeType(u.Field(i).Type(), seen)
		}
	}
}

// callbacks names the methods a standard library function may call on what it
// is given. The second result is false when that is not known.
func callbacks(name string) ([]string, bool) {
	text := []string{"String", "Error", "Format", "GoString"}
	stream := []string{"Write", "WriteString", "Read", "ReadRune", "UnreadRune", "Scan"}
	switch {
	case strings.HasPrefix(name, "fmt."):
		return append(text, stream...), true
	case strings.HasPrefix(name, "(*testing.common)."), strings.HasPrefix(name, "strconv."), strings.HasPrefix(name, "strings."):
		return text, true
	case name == "encoding/json.Unmarshal":
		return []string{"UnmarshalJSON", "UnmarshalText"}, true
	case name == "encoding/json.Marshal", name == "encoding/json.MarshalIndent":
		return []string{"MarshalJSON", "MarshalText", "IsZero"}, true
	case name == "encoding/json.NewEncoder":
		return []string{"Write"}, true
	case name == "encoding/json.NewDecoder":
		return []string{"Read"}, true
	case strings.HasPrefix(name, "(*encoding/json.Encoder)."):
		return []string{"MarshalJSON", "MarshalText", "IsZero", "Write"}, true
	case strings.HasPrefix(name, "(*encoding/json.Decoder)."):
		return []string{"UnmarshalJSON", "UnmarshalText", "Read"}, true
	case strings.HasPrefix(name, "encoding/json."), strings.HasPrefix(name, "(*encoding/json."):
		return append(stream, "MarshalJSON", "UnmarshalJSON", "MarshalText", "UnmarshalText", "IsZero", "Error"), true
	case name == "reflect.ValueOf", name == "reflect.TypeOf", name == "reflect.DeepEqual":
		return nil, true
	case name == "errors.As", name == "errors.Is", name == "errors.Unwrap", name == "errors.Join":
		return []string{"Is", "As", "Unwrap", "Error"}, true
	}
	return nil, false
}

// loseType accounts for the methods of a type that unseen code may call.
func (in *interp) loseType(n *types.Named) {
	pkg := n.Obj().Pkg().Path()
	if !in.bounded {
		in.lose(pkg+"::type "+n.Obj().Name(), in.callName)
		return
	}
	for _, name := range in.calls {
		obj, _, _ := types.LookupFieldOrMethod(types.NewPointer(n), true, n.Obj().Pkg(), name)
		if m, ok := obj.(*types.Func); ok {
			if sig, ok := m.Type().(*types.Signature); ok && sig.Recv() != nil && types.IsInterface(sig.Recv().Type()) {
				in.lostDyn[name] = true
			} else {
				in.lose(funcID(m), in.callName)
			}
		}
	}
}

// releaseReflected gives up on what reflection holds, once something may use
// it to call a function or method.
func (in *interp) releaseReflected() {
	held := in.reflected
	in.reflected = nil
	name := in.callName
	for _, v := range held {
		in.callName = "reflect.Value"
		in.escape(v)
	}
	in.callName = name
}

// loseFunc accounts for a function that unseen code may call at any time with
// any argument.
func (in *interp) loseFunc(v val) {
	f, ok := v.ref.(*funcV)
	if !ok {
		return
	}
	if in.depth > 40 {
		in.abort("callback depth")
	}
	sig, _ := orNil(v.t).Underlying().(*types.Signature)
	if f.lit == nil {
		id := funcID(f.fn)
		if id != "" {
			in.lose(id, in.callName)
		}
		n := in.g.fns[id]
		if n == nil || n.decl.Body == nil {
			if f.recv != nil {
				in.escape(*f.recv)
			}
			return
		}
		sig = f.fn.Type().(*types.Signature)
	}
	if sig == nil {
		sig, _ = f.u.info.Types[f.lit].Type.(*types.Signature)
	}
	key := any(f)
	if f.lit != nil {
		key = f.lit
	}
	if in.losing[key] {
		return
	}
	in.losing[key] = true
	defer delete(in.losing, key)
	var args []val
	for i := 0; sig != nil && i < sig.Params().Len(); i++ {
		args = append(args, unknown(sig.Params().At(i).Type()))
	}
	mark, hits := in.mark(), in.hits
	defer func() {
		if in.hits != hits {
			in.leak = true // unseen code gets the result, or the panic
		}
	}()
	in.branch(false, func() ctl {
		var rs []val
		if f.lit != nil {
			rs = in.invoke(f.own, f.u, f.lit.Type, nil, f.lit.Body, f.env, nil, args, sig)
		} else {
			n := in.g.fns[funcID(f.fn)]
			recv := f.recv
			if recv == nil && n.decl.Recv != nil {
				u := unknown(sig.Recv().Type())
				recv = &u
			}
			rs = in.invoke(n, n.u, n.decl.Type, n.decl.Recv, n.decl.Body, nil, recv, args, sig)
		}
		for _, r := range rs {
			in.escape(r)
		}
		return cNext
	}, func() ctl { return cNext })
	for _, w := range in.log[mark:] {
		in.escaped[w.c] = true // the function may run again later
	}
	in.havocSince(mark, false)
}

func (in *interp) invoke(own *fn, u *unit, ft *ast.FuncType, recvL *ast.FieldList, body *ast.BlockStmt, up *env, recv *val, args []val, sig *types.Signature) []val {
	if st := in.override; st != nil && st.kind == siteBody && own == st.owner && body == own.decl.Body {
		in.hits++
		lit := st.node.(*ast.FuncLit)
		ft, body, recvL = lit.Type, lit.Body, nil
		if recv != nil {
			args = append([]val{*recv}, args...)
		}
	}
	in.depth++
	deferring := in.deferring
	if in.depth > 120 {
		in.abort("call depth")
	}
	e := newEnv(up)
	bind := func(id *ast.Ident, v val) {
		if o := u.info.Defs[id]; o != nil {
			w := copyVal(v)
			e.m[o] = &cell{w}
		}
	}
	if recvL != nil && recv != nil && len(recvL.List) > 0 && len(recvL.List[0].Names) > 0 {
		bind(recvL.List[0].Names[0], *recv)
	}
	i := 0
	for _, f := range ft.Params.List {
		if len(f.Names) == 0 {
			i++
			continue
		}
		for _, n := range f.Names {
			v := unknown(nil)
			if i < len(args) {
				v = args[i]
			}
			bind(n, v)
			i++
		}
	}
	fr := &frame{own: own, u: u, up: in.fr}
	named := false
	if ft.Results != nil {
		for _, f := range ft.Results.List {
			t := u.info.Types[f.Type].Type
			k := max(1, len(f.Names))
			for j := 0; j < k; j++ {
				c := &cell{zero(t)}
				fr.results = append(fr.results, c)
				fr.rt = append(fr.rt, t)
				if len(f.Names) > 0 {
					named = true
					if o := u.info.Defs[f.Names[j]]; o != nil {
						e.m[o] = c
					}
				}
			}
		}
	}
	old, maybe, tctl, label := in.fr, in.maybe, in.tctl, in.labelFor
	in.fr, in.labelFor = fr, ""
	c := in.guard(func() ctl { return in.block(body.List, e) })
	in.fr = fr
	if c == cReturn && named {
		for i, r := range fr.results {
			in.set(r, fr.ret[i])
		}
	}
	recov, panicV, recDepth := in.recov, in.panicV, in.recDepth
	if in.ran {
		fr.defers = nil // the tests run first
	}
	for i := len(fr.defers) - 1; i >= 0; i-- {
		in.recDepth = in.depth + 1
		d := fr.defers[i]
		in.recov = false
		if c != cPanic {
			in.panicV = val{k: kNil}
		}
		dc := in.guard(func() ctl { d(); return cNext })
		if dc != cNext && dc != cReturn {
			c = dc
		} else if in.recov && c == cPanic {
			c = cReturn
			fr.ret = make([]val, len(fr.results))
			for i, r := range fr.results {
				fr.ret[i] = r.v
			}
		}
		in.recov = false
	}
	in.recov, in.recDepth = recov, recDepth
	if c != cPanic {
		in.panicV = panicV
	}
	if named && c == cReturn {
		for i, r := range fr.results {
			fr.ret[i] = r.v
		}
	}
	tainted := in.tctl > tctl
	if fr.partial {
		in.havocSince(fr.mark, false)
	}
	in.fr, in.maybe, in.tctl, in.labelFor = old, maybe, tctl, label
	in.depth--
	in.deferring = deferring
	switch c {
	case cPanic, cFail, cStop, cAbort:
		if len(fr.may) > 0 && c == cPanic {
			in.doubtPanic()
			break // it may have returned before the panic
		}
		panic(unwind{c})
	}
	ret := fr.ret
	if len(fr.results) == 0 {
		return nil
	}
	if ret == nil || c != cReturn {
		if len(fr.may) == 0 {
			ret = make([]val, len(fr.results))
			for i, t := range fr.rt {
				ret[i] = unknown(t)
			}
		} else {
			ret, fr.may = fr.may[0], fr.may[1:]
		}
	}
	for _, m := range fr.may {
		ret = in.joinAll(ret, m, false)
	}
	if tainted {
		for i := range ret {
			ret[i].taint = true
		}
	}
	if in.changed[own] && in.quiet == 0 && body == own.decl.Body && len(in.results[own]) < maxResults {
		in.results[own] = append(in.results[own], val{k: kTuple, ref: slices.Clone(ret)})
	}
	return ret
}

// doubtPanic notes that a call may or may not panic. The walk goes on as if it
// did not, which is only right when nothing further up recovers.
func (in *interp) doubtPanic() {
	if in.deferring > 0 {
		in.wild = true
		in.why["may or may not panic under a deferred call"] = true
	}
}

func (in *interp) conversion(v val, t types.Type) val {
	if v.k == kUnknown {
		return unknown(t).withT(v.taint)
	}
	if _, ok := types.Unalias(t).(*types.TypeParam); ok {
		return unknown(t).withT(deepTaint(v)) // which conversion this is depends on the instance
	}
	if types.IsInterface(t) {
		return in.convert(v, t)
	}
	if s, ok := v.ref.(*sliceV); ok {
		_, from := arrayOf(v.t)
		if to, ok := arrayOf(t); ok && !from {
			if int64(s.len) < to.Len() {
				panic(unwind{cPanic})
			}
			v.t, v.ref = t, &sliceV{a: s.a, off: s.off, len: int(to.Len()), cap: int(to.Len())}
			return copyVal(v)
		}
		if _, ok := t.Underlying().(*types.Pointer); ok {
			in.escape(v)
			return val{k: kUnknown, t: t, nn: s.len > 0, taint: deepTaint(v)}
		}
	}
	switch u := t.Underlying().(type) {
	case *types.Basic:
		if v.k == kConst {
			if u.Info()&types.IsString != 0 && v.c.Kind() == constant.Int {
				i, _ := v.asInt()
				return constV(constant.MakeString(string(rune(i))), t).withT(v.taint)
			}
			if u.Info()&types.IsInteger != 0 && v.c.Kind() == constant.Float {
				f, _ := constant.Float64Val(v.c)
				return fit(constant.MakeInt64(int64(f)), t).withT(v.taint)
			}
			return fit(v.c, t).withT(v.taint)
		}
		if s, ok := v.ref.(*sliceV); ok && u.Info()&types.IsString != 0 {
			var b strings.Builder
			taint := v.taint
			for i := 0; i < s.len; i++ {
				c := s.a[s.off+i].v
				n, ok := c.asInt()
				taint = taint || c.taint
				if !ok {
					return unknown(t).withT(deepTaint(v))
				}
				if isByteSlice(v.t) {
					b.WriteByte(byte(n))
				} else {
					b.WriteRune(rune(n))
				}
			}
			return constV(constant.MakeString(b.String()), t).withT(taint)
		}
		if v.k == kNil && u.Info()&types.IsString != 0 {
			return constV(constant.MakeString(""), t).withT(v.taint)
		}
		return unknown(t).withT(v.taint)
	case *types.Slice:
		if s, ok := v.asStr(); ok {
			out := &sliceV{}
			add := func(n int64) {
				out.a = append(out.a, &cell{constV(constant.MakeInt64(n), u.Elem()).withT(v.taint)})
			}
			if len(s) > 1<<14 {
				return unknown(t).withT(v.taint)
			}
			if isByteSlice(t) {
				for i := 0; i < len(s); i++ {
					add(int64(s[i]))
				}
			} else {
				for _, r := range s {
					add(int64(r))
				}
			}
			out.len, out.cap, out.spare = len(out.a), len(out.a), true
			return val{k: kSlice, t: t, ref: out, taint: v.taint}
		}
	}
	v.t = t
	return v
}

func isByteSlice(t types.Type) bool {
	if t == nil {
		return false
	}
	s, ok := t.Underlying().(*types.Slice)
	if !ok {
		return false
	}
	b, ok := s.Elem().Underlying().(*types.Basic)
	return ok && b.Kind() == types.Uint8
}
