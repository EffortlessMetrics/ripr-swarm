package main

// The bounded evaluator. It walks one test through the loaded source with the
// concrete inputs the test names, follows both sides of anything it cannot
// decide, and records what every changed site saw. A second walk replaces one
// site with its previous behaviour and asks whether an assertion would then
// fail. It never runs the analysed program.

import (
	"go/ast"
	"go/constant"
	"go/token"
	"go/types"
	"go/version"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"time"
)

type ctl uint8

const (
	cNext ctl = iota
	cBreak
	cContinue
	cReturn
	cPanic
	cFail // the test stopped after reporting a failure
	cStop // the test stopped without one (Skip, Goexit)
	cAbort
)

type unwind struct{ c ctl }

type env struct {
	up *env
	m  map[types.Object]*cell
}

func (e *env) get(o types.Object) *cell {
	for ; e != nil; e = e.up {
		if c := e.m[o]; c != nil {
			return c
		}
	}
	return nil
}

func newEnv(up *env) *env { return &env{up: up, m: map[types.Object]*cell{}} }

type logEnt struct {
	c   *cell
	old val
}

type loop struct {
	partial bool
	mark    int
}

type frame struct {
	own     *fn
	u       *unit
	ret     []val
	may     [][]val
	partial bool
	mark    int
	up      *frame // of the caller
	results []*cell
	rt      []types.Type
	defers  []func()
	loops   []*loop
	label   string
}

type obs struct {
	same       tri // whether old and new agree here
	test, kase string
	new, old   val
	hit        bool // concrete and different
	sure       bool // reached for certain with concrete values
	operands   map[string]val
}

type interp struct {
	g         *graph
	sites     map[ast.Node]*site
	override  *site
	globals   map[string]*cell
	log       []logEnt
	maybe     int
	tctl      int
	steps     int
	limit     int
	deadline  time.Time
	depth     int
	fr        *frame
	lost      map[string]bool
	lostDyn   map[string]bool
	lostSig   map[string]bool
	leak      bool
	hits      int  // how often the previous behaviour was put in place
	failed    bool // an assertion failed for certain
	mayFail   bool // an assertion depending on the change may fail
	sawFail   bool
	kase      []string
	obs       map[*site][]obs
	stdout    *cell
	aborted   bool
	recov     bool
	test      *fn
	seeds     [][]val
	why       map[string]bool // what stopped or blurred this walk
	inOld     bool
	quiet     int
	labelFor  string
	callName  string
	epoch     int  // counts marks and rollbacks of the undo log
	asked     bool // the changed call surely got different arguments
	clock     int
	deferring int // deferred calls up the stack that might recover
	first     []string
	trail     []string // recent decided branches, for diagnosis
	failAt    []string
	failCase  string        // the row or subtest of the first sure failure
	exits     bool          // the program may have ended before its tests ran
	starting  *fn           // TestMain, while it runs
	mayStop   bool          // so this test may not run at all
	changed   map[*fn]bool  // functions with a changed site
	results   map[*fn][]val // what each call of them gave
	losing    map[any]bool
	calls     []string // methods the current unseen call may use, when bounded
	bounded   bool
	reflected []val           // values held by reflect.Value
	escaped   map[*cell]bool  // memory that unseen code may still hold
	panicV    val             // what recover returns while a panic unwinds
	dropped   map[string]bool // element types of references that a join forgot
	unordered bool            // ranged over a map with several entries
	reverse   bool            // range over maps the other way round
	recDepth  int             // call depth at which recover works
	effects   uint64          // digest of the calls with unseen effects, in order
	dirty     []string        // package variables left depending on the change
	left      []string        // package variables left depending on it, or just different
	before    map[string]val  // operands of the changed expression, taken before it ran
	undone    map[*cell]val   // what the last spec had written
	older     map[*cell]*cell // elements append copied, or left where they were
	newer     map[*cell]*cell
	twice     map[*cell]*cell // last element of a grown slice -> what append put after it
	wild      bool            // wrote through an unknown reference to such a type
	beyond    bool            // met something that unsupported names
	late      bool            // stopped because the time was up
	ran       bool            // TestMain got to the tests
	answered  bool            // a method that a modelled call used gave a tainted answer
	check     checkKind       // the strongest check that surely failed
	decided   []decided       // conditions depending on the change around this point
	callExpr  *ast.CallExpr   // the library call being modelled, and its scope
	callEnv   *env
}

const maxResults = 200

func newInterp(g *graph, sites map[ast.Node]*site, limit int, deadline time.Time) *interp {
	changed := map[*fn]bool{}
	for _, s := range sites {
		changed[s.owner] = true
	}
	return &interp{g: g, changed: changed, results: map[*fn][]val{}, sites: sites, epoch: 1, globals: map[string]*cell{}, limit: limit, deadline: deadline,
		lost: map[string]bool{}, lostDyn: map[string]bool{}, lostSig: map[string]bool{},
		why: map[string]bool{}, dropped: map[string]bool{}, losing: map[any]bool{}, escaped: map[*cell]bool{}, twice: map[*cell]*cell{}, older: map[*cell]*cell{}, newer: map[*cell]*cell{}, panicV: val{k: kNil}, obs: map[*site][]obs{}, stdout: &cell{strV("")}}
}

func (in *interp) tick() {
	in.steps += 1 + work/4
	work = 0
	if in.steps > in.limit {
		in.abort("step budget")
	}
	if in.steps >= in.clock {
		in.clock = in.steps + 1024
		if time.Now().After(in.deadline) {
			in.late = true
			in.abort("time budget")
		}
		var m runtime.MemStats
		if runtime.ReadMemStats(&m); m.HeapAlloc > heapLimit {
			in.abort("memory budget")
		}
	}
}

func (in *interp) abort(why string) {
	in.aborted = true
	in.why["stopped: "+why] = true
	panic(unwind{cAbort})
}

// abortForm stops at a form of statement that the walk does not follow.
func (in *interp) abortForm(what string) {
	in.beyond = true
	in.abort(what)
}

// unsupported notes a feature of the program that the walk only recognises, so
// that nothing is claimed from it.
func (in *interp) unsupported(what string) {
	in.wild = true
	in.beyond = true
	in.why[what] = true
}

func (in *interp) lose(id, why string) {
	if !in.lost[id] {
		in.lost[id] = true
		in.why["lost "+id+" to "+why] = true
	}
}

func (in *interp) set(c *cell, v val) {
	if in.tctl > 0 {
		v.taint = true
	}
	in.log = append(in.log, logEnt{c, c.v})
	c.v = v
	if v.taint {
		// A part of a value that depends on the change depends on it too.
		for _, f := range parts(v) {
			if !f.v.taint {
				in.set(f, f.v.withT(true))
			}
		}
	}
}

// guard turns an unwinding expression into an ordinary control result.
func (in *interp) guard(f func() ctl) (c ctl) {
	maybe, tctl, depth, deferring, fr, nk, nd := in.maybe, in.tctl, in.depth, in.deferring, in.fr, len(in.kase), len(in.decided)
	defer func() {
		if r := recover(); r != nil {
			u, ok := r.(unwind)
			if !ok {
				panic(r)
			}
			c = u.c
			if c == cPanic && in.panicV.k == kNil {
				in.panicV = val{k: kUnknown, nn: true, taint: in.tctl > 0} // a runtime panic
			}
			in.maybe, in.tctl, in.depth, in.deferring, in.fr, in.kase = maybe, tctl, depth, deferring, fr, in.kase[:nk]
			in.decided = in.decided[:nd]
			if c == cAbort {
				panic(r)
			}
		}
	}()
	return f()
}

// mark names the current point of the undo log. Values made after it are not
// shared with anything older, so they may be changed in place until the next
// mark.
func (in *interp) mark() int {
	in.epoch++
	return len(in.log)
}

func (in *interp) rollback(mark int) map[*cell]val {
	in.epoch++
	now := map[*cell]val{}
	for i := len(in.log) - 1; i >= mark; i-- {
		e := in.log[i]
		if _, ok := now[e.c]; !ok {
			now[e.c] = e.c.v
		}
		e.c.v = e.old
	}
	in.log = in.log[:mark]
	return now
}

func (in *interp) havocSince(mark int, taint bool) {
	seen := map[*cell]bool{}
	for i := mark; i < len(in.log); i++ {
		c := in.log[i].c
		if !seen[c] {
			seen[c] = true
		}
	}
	for c := range seen {
		in.drop(c.v)
		in.set(c, unknown(c.v.t).withT(taint || deepTaint(c.v)))
	}
}

func (in *interp) join(a, b val) val {
	t := a.t
	if a.t == nil || b.t == nil || !types.Identical(a.t, b.t) {
		// The two sides hold different types, so only the declared type of
		// the place they meet in, which the caller knows, is certain.
		t = nil
		if (a.t == nil) == (b.t == nil) && a.t != nil && typeKey(a.t) == typeKey(b.t) {
			t = a.t
		}
	}
	if a.k == b.k && a.ref == nil && b.ref == nil && equal(a, b, false, 3) == yes && a.k != kUnknown {
		return a.withT(b.taint)
	}
	if a.k == b.k && a.ref != nil && comparableRef(a.ref) && a.ref == b.ref {
		return a.withT(b.taint)
	}
	in.drop(a)
	in.drop(b)
	u := unknown(t)
	u.nn = isNil(a) == no && isNil(b) == no
	u.taint = deepTaint(a) || deepTaint(b)
	return u
}

// drop records the memory a forgotten value refers to, so that a write through
// an unknown pointer, slice or map of the same type is not missed.
func (in *interp) drop(v val) {
	seen := map[any]bool{}
	var walk func(v val)
	walk = func(v val) {
		work++
		if v.ref == nil || len(seen) > 2000 {
			return
		}
		if comparableRef(v.ref) {
			if seen[v.ref] {
				return
			}
			seen[v.ref] = true
		}
		switch r := v.ref.(type) {
		case *cell:
			if r.v.t != nil {
				in.dropped[typeKey(r.v.t)] = true
			}
			walk(r.v)
		case *structV:
			for _, c := range r.f {
				walk(c.v)
			}
		case *sliceV:
			if r.len > 0 && orNil(v.t) != nil {
				if s, ok := v.t.Underlying().(*types.Slice); ok {
					in.dropped[typeKey(s.Elem())] = true
				}
			}
			for i := 0; i < r.len; i++ {
				walk(r.a[r.off+i].v)
			}
		case *mapV:
			if v.t != nil {
				in.dropped[typeKey(v.t)] = true
			}
			walk(r.c.v)
		case *mapData:
			for _, e := range r.m {
				walk(e[1])
			}
		}
	}
	walk(v)
}

func comparableRef(r any) bool {
	_, tup := r.([]val)
	return !tup
}

// spec runs f and undoes everything it did.
func (in *interp) spec(f func() val) (v val) {
	mark, leak, fail, may, saw := in.mark(), in.leak, in.failed, in.mayFail, in.sawFail
	in.quiet++
	c := in.guard(func() ctl { v = f(); return cNext })
	in.quiet--
	if c != cNext {
		v = unknown(nil)
	}
	in.undone = in.rollback(mark)
	in.leak, in.failed, in.mayFail, in.sawFail = leak, fail, may, saw
	return v
}

// branch follows both sides of an undecided condition and joins the results.
func (in *interp) branch(taint bool, a, b func() ctl) ctl {
	run := func(f func() ctl) (c ctl, w map[*cell]val, ret []val, failed bool) {
		mark, saw := in.mark(), in.sawFail
		in.sawFail = false
		in.maybe++
		if taint {
			in.tctl++
		}
		c = in.guard(f)
		in.maybe--
		if taint {
			in.tctl--
		}
		ret = in.fr.ret
		w = in.rollback(mark)
		failed = in.sawFail || c == cFail
		in.sawFail = saw
		return
	}
	apply := func(w map[*cell]val) {
		for c, v := range w {
			in.set(c, v)
		}
	}
	ca, wa, ra, fa := run(a)
	cb, wb, rb, fb := run(b)
	if fa != fb {
		// The suite passes today, so the failing side is not the one taken.
		if taint {
			in.mayFail = true
		}
		if fa {
			ca, wa, ra = cb, wb, rb
		}
		apply(wa)
		in.fr.ret = ra
		return ca
	}
	if (ca == cPanic) != (cb == cPanic) {
		in.doubtPanic()
		if taint {
			in.mayFail = true
		}
		if ca == cPanic {
			ca, wa, ra = cb, wb, rb
		}
		apply(wa)
		in.fr.ret = ra
		return ca
	}
	all := map[*cell]bool{}
	for c := range wa {
		all[c] = true
	}
	for c := range wb {
		all[c] = true
	}
	for c := range all {
		va, ok := wa[c]
		if !ok {
			va = c.v
		}
		vb, ok := wb[c]
		if !ok {
			vb = c.v
		}
		in.set(c, in.join(va, vb).withT(taint))
	}
	if ca == cb {
		if ca == cReturn {
			in.fr.ret = in.joinAll(ra, rb, taint)
		}
		return ca
	}
	in.oneSided(ca, ra, taint)
	in.oneSided(cb, rb, taint)
	if ca == cNext {
		return cNext
	}
	if cb == cNext {
		return cNext
	}
	return cNext
}

func (in *interp) joinAll(a, b []val, taint bool) []val {
	if len(a) != len(b) {
		return nil
	}
	out := make([]val, len(a))
	for i := range a {
		out[i] = in.join(a[i], b[i]).withT(taint)
	}
	return out
}

// oneSided notes that control may already have left this point.
func (in *interp) oneSided(c ctl, ret []val, taint bool) {
	fr := in.fr
	switch c {
	case cReturn:
		r := make([]val, len(ret))
		for i := range ret {
			r[i] = ret[i].withT(taint)
		}
		fr.may = append(fr.may, r)
		if !fr.partial {
			fr.partial, fr.mark = true, in.mark()
			in.maybe++
			if taint {
				in.tctl++
			}
		}
	case cBreak, cContinue:
		for _, l := range fr.loops {
			if !l.partial {
				l.partial, l.mark = true, in.mark()
				in.maybe++
				if taint {
					in.tctl++
				}
			}
		}
	case cStop, cFail:
		in.maybe++
	}
}

func (in *interp) block(list []ast.Stmt, e *env) ctl {
	for _, s := range list {
		if c := in.stmt(s, e); c != cNext {
			return c
		}
	}
	return cNext
}

func (in *interp) info() *types.Info { return in.fr.u.info }

func (in *interp) stmt(s ast.Stmt, e *env) ctl {
	in.tick()
	if st := in.sites[s]; st != nil && st.kind == siteNewStmt {
		if in.back(st) {
			in.hits++
			in.shadow(func() { in.stmt1(s, e) })
			in.tctl++ // everything later in this frame may differ
			return cNext
		}
		in.see(st, boolV(true), boolV(false), e)
	} else if st != nil && st.kind == siteOpaque {
		in.see(st, unknown(nil), unknown(nil), e)
	}
	return in.stmt1(s, e)
}

// shadow marks whatever f would have written as depending on the change.
func (in *interp) shadow(f func()) {
	mark, leak := in.mark(), in.leak
	fail, may, saw := in.failed, in.mayFail, in.sawFail
	in.quiet++
	in.tctl++
	fr, maybe, tctl, deferring := in.fr, in.maybe, in.tctl, in.deferring
	saved, loops := *fr, make([]loop, len(fr.loops))
	for i, l := range fr.loops {
		loops[i] = *l
	}
	in.guard(func() ctl {
		f()
		for i := len(fr.defers) - 1; i >= len(saved.defers); i-- {
			fr.defers[i]() // what it deferred belongs to it
		}
		return cNext
	})
	*fr = saved
	for i, l := range fr.loops {
		*l = loops[i]
	}
	in.maybe, in.tctl, in.deferring = maybe, tctl, deferring
	in.tctl--
	in.quiet--
	leaked := in.leak
	w := in.rollback(mark)
	in.failed, in.mayFail, in.sawFail = fail, may, saw
	in.leak = leak || leaked
	for c := range w {
		in.set(c, c.v.withT(true))
	}
}

func (in *interp) cond(x ast.Expr, e *env, then func()) (val, bool) {
	st := in.sites[x]
	v := in.eval(x, e)
	if st != nil && in.back(st) {
		now := in.spec(func() val { return in.raw(x, e) })
		nb, ok1 := now.asBool()
		ob, ok2 := v.asBool()
		if !ok1 || !ok2 || nb != ob {
			if then != nil && (!ok1 || nb) {
				in.shadow(then)
			}
			in.tctl++
			return v.withT(true), true
		}
	}
	if _, ok := v.asBool(); !ok {
		in.unsure(x, "undecided")
	} else if verbose {
		p := in.g.p.fset.Position(x.Pos())
		in.trail = append(in.trail, filepath.Base(p.Filename)+":"+strconv.Itoa(p.Line)+"="+v.show())
		if len(in.trail) > 14 {
			in.trail = in.trail[1:]
		}
	}
	return v, false
}

// back says whether the previous version of st is in place in this walk.
func (in *interp) back(st *site) bool {
	o := in.override
	return o != nil && (o == st || o.node == nil && slices.Contains(o.group, st))
}

// unsure notes the first few places where the walk could not tell what happens.
func (in *interp) unsure(n ast.Node, what string) {
	if len(in.first) < 6 {
		p := in.g.p.fset.Position(n.Pos())
		in.first = append(in.first, filepath.Base(p.Filename)+":"+strconv.Itoa(p.Line)+" "+what)
	}
}

func (in *interp) stmt1(s ast.Stmt, e *env) ctl {
	switch s := s.(type) {
	case nil, *ast.EmptyStmt:
	case *ast.BlockStmt:
		return in.block(s.List, newEnv(e))
	case *ast.ExprStmt:
		in.eval(s.X, e)
	case *ast.DeclStmt:
		gd, ok := s.Decl.(*ast.GenDecl)
		if !ok || gd.Tok != token.VAR {
			return cNext
		}
		for _, sp := range gd.Specs {
			vs := sp.(*ast.ValueSpec)
			vals := in.evalList(vs.Values, len(vs.Names), e)
			for i, n := range vs.Names {
				o := in.info().Defs[n]
				if o == nil {
					continue
				}
				v := zero(o.Type())
				if vals != nil {
					v = in.convert(vals[i], o.Type())
				}
				e.m[o] = &cell{copyVal(v)}
			}
		}
	case *ast.AssignStmt:
		in.assign(s, e)
	case *ast.IncDecStmt:
		p := in.place(s.X, e)
		v := in.read(p, s.X, e)
		op := token.ADD
		if s.Tok == token.DEC {
			op = token.SUB
		}
		in.storeAt(p, in.binop(op, v, constV(constant.MakeInt64(1), v.t), v.t), s.X, e)
	case *ast.IfStmt:
		e = newEnv(e)
		if s.Init != nil {
			if c := in.stmt(s.Init, e); c != cNext {
				return c
			}
		}
		v, _ := in.cond(s.Cond, e, func() { in.block(s.Body.List, newEnv(e)) })
		then := func() ctl { return in.block(s.Body.List, newEnv(e)) }
		els := func() ctl {
			if s.Else == nil {
				return cNext
			}
			return in.stmt1(s.Else, e)
		}
		if b, ok := v.asBool(); ok {
			if v.taint {
				in.tctl++
				in.decided = append(in.decided, decided{s.Cond, b, e, in.fr})
			}
			var c ctl
			if b {
				c = then()
			} else {
				c = els()
			}
			if v.taint && in.tctl > 0 {
				in.tctl--
			}
			if v.taint {
				in.decided = in.decided[:len(in.decided)-1]
			}
			return c
		}
		return in.branch(v.taint, func() ctl { in.refine(s.Cond, true, e); return then() },
			func() ctl { in.refine(s.Cond, false, e); return els() })
	case *ast.ForStmt:
		return in.forLoop(s, e)
	case *ast.RangeStmt:
		return in.rangeLoop(s, e)
	case *ast.SwitchStmt:
		return in.switchStmt(s, e)
	case *ast.TypeSwitchStmt:
		return in.typeSwitch(s, e)
	case *ast.ReturnStmt:
		fr := in.fr
		n := len(fr.results)
		if len(s.Results) == 0 {
			fr.ret = make([]val, n)
			for i, c := range fr.results {
				fr.ret[i] = c.v
			}
		} else {
			results := func(xs []ast.Expr) []val {
				ret := make([]val, n)
				for i, v := range in.evalList(xs, n, e) {
					if i < n {
						ret[i] = copyVal(in.convert(v, fr.rt[i]))
						if in.tctl > 0 {
							ret[i].taint = true
						}
					}
				}
				return ret
			}
			st := in.sites[s]
			switch {
			case st == nil || st.olds == nil:
				fr.ret = results(s.Results)
			case in.back(st):
				in.hits++
				fr.ret = results(st.olds)
				for i := range fr.ret {
					fr.ret[i].taint = true
				}
			default:
				old := in.spec(func() val { return val{k: kTuple, ref: results(st.olds)} })
				undone := in.undone
				in.current(st, e, func() val { fr.ret = results(s.Results); return val{} })
				was = undone
				in.see(st, val{k: kTuple, ref: fr.ret}, old, e)
				was = nil
			}
		}
		return cReturn
	case *ast.BranchStmt:
		if s.Label != nil {
			in.fr.label = s.Label.Name
		} else {
			in.fr.label = ""
		}
		switch s.Tok {
		case token.BREAK:
			return cBreak
		case token.CONTINUE:
			return cContinue
		case token.FALLTHROUGH:
			return cNext
		}
		in.abortForm("goto")
	case *ast.LabeledStmt:
		in.labelFor = s.Label.Name
		return in.stmt(s.Stmt, e)
	case *ast.DeferStmt:
		call := s.Call
		f, args := in.prepare(call, e)
		if f.fn == nil || in.g.fns[funcID(f.fn)] != nil {
			in.deferring++
		}
		in.fr.defers = append(in.fr.defers, func() { in.apply(f, args, call, e) })
	case *ast.GoStmt:
		// Order against the rest is unknown: run it as something that may
		// have happened, then forget the state it touched.
		mark := in.mark()
		if in.inOld {
			// A check in the goroutine sees what is there when it runs.
			ast.Inspect(s.Call, func(n ast.Node) bool {
				if c, ok := n.(*ast.CallExpr); ok && isFailMethod(calledFunc(in.info(), c)) {
					in.mayFail = true
				}
				return true
			})
		}
		in.branch(false, func() ctl { in.eval(s.Call, e); return cNext }, func() ctl { return cNext })
		in.havocSince(mark, false)
	case *ast.SendStmt:
		in.effect("send")
		v := in.eval(s.Value, e)
		if in.tctl > 0 || deepTaint(v) || deepTaint(in.eval(s.Chan, e)) {
			in.leak = true // what a receiver gets depends on the change
		}
		in.escape(v)
		in.eval(s.Chan, e)
	case *ast.SelectStmt:
		alts := []func() ctl{}
		for _, c := range s.Body.List {
			cc := c.(*ast.CommClause)
			alts = append(alts, func() ctl {
				e := newEnv(e)
				if cc.Comm != nil {
					if c := in.stmt(cc.Comm, e); c != cNext {
						return c
					}
				}
				return in.block(cc.Body, e)
			})
		}
		return in.breakable(func() ctl { return in.anyOf(alts, false) })
	default:
		in.abortForm("statement form")
	}
	return cNext
}

func (in *interp) anyOf(alts []func() ctl, taint bool) ctl {
	switch len(alts) {
	case 0:
		return cNext
	case 1:
		return in.branch(taint, alts[0], func() ctl { return cNext })
	case 2:
		return in.branch(taint, alts[0], alts[1])
	}
	return in.branch(taint, alts[0], func() ctl { return in.anyOf(alts[1:], taint) })
}

// breakable runs a switch or select, absorbing its own break.
func (in *interp) breakable(f func() ctl) ctl {
	label := in.labelFor
	in.labelFor = ""
	fr := in.fr
	l := &loop{}
	maybe, tctl := in.maybe, in.tctl
	fr.loops = append(fr.loops, l)
	partial := fr.partial
	c := f()
	fr.loops = fr.loops[:len(fr.loops)-1]
	if l.partial {
		in.havocSince(l.mark, false)
		if fr.partial == partial {
			in.maybe, in.tctl = maybe, tctl
		}
	}
	if c == cBreak && (fr.label == "" || fr.label == label) {
		return cNext
	}
	return c
}

// refine uses what taking a branch implies about a compared variable.
func (in *interp) refine(x ast.Expr, truth bool, e *env) {
	switch x := ast.Unparen(x).(type) {
	case *ast.UnaryExpr:
		if x.Op == token.NOT {
			in.refine(x.X, !truth, e)
		}
	case *ast.BinaryExpr:
		switch {
		case x.Op == token.LAND && truth, x.Op == token.LOR && !truth:
			in.refine(x.X, truth, e)
			in.refine(x.Y, truth, e)
		case x.Op == token.EQL || x.Op == token.NEQ:
			id, ok := ast.Unparen(x.X).(*ast.Ident)
			if !ok {
				return
			}
			c := e.get(in.info().Uses[id])
			if c == nil || c.v.k != kUnknown {
				return
			}
			y := in.spec(func() val { return in.eval(x.Y, e) })
			same := (x.Op == token.EQL) == truth
			if y.k == kNil {
				if same {
					v := val{k: kNil, t: c.v.t, taint: c.v.taint}
					in.set(c, v)
				} else {
					v := c.v
					v.nn = true
					in.set(c, v)
				}
			} else if same && y.k == kConst {
				in.set(c, y.withT(c.v.taint))
			}
		}
	case *ast.Ident:
		c := e.get(in.info().Uses[x])
		if c != nil && c.v.k == kUnknown {
			in.set(c, boolV(truth).withT(c.v.taint))
		}
	}
}

func (in *interp) forLoop(s *ast.ForStmt, e *env) ctl {
	label := in.labelFor
	in.labelFor = ""
	e = newEnv(e)
	if s.Init != nil {
		if c := in.stmt(s.Init, e); c != cNext {
			return c
		}
	}
	return in.loop(label, func(run func(func() ctl) (ctl, bool)) (ctl, bool) {
		for {
			in.tick()
			v := boolV(true)
			if s.Cond != nil {
				v, _ = in.cond(s.Cond, e, nil)
			}
			b, ok := v.asBool()
			if !ok {
				return in.fuzzyLoop(v.taint, func() ctl {
					in.refine(s.Cond, true, e)
					c := in.block(s.Body.List, newEnv(e))
					if s.Post != nil && (c == cNext || c == cContinue) {
						in.stmt(s.Post, e)
					}
					return c
				}), true
			}
			if !b {
				return cNext, true
			}
			if c, stop := run(func() ctl { return in.block(s.Body.List, newEnv(e)) }); stop {
				return c, true
			}
			if !in.sharedLoops() {
				// Each iteration has its own copy of the loop variables,
				// made before the post statement changes them.
				ne := newEnv(e.up)
				for o, c := range e.m {
					ne.m[o] = &cell{copyVal(c.v)}
				}
				e = ne
			}
			if s.Post != nil {
				in.stmt(s.Post, e)
			}
		}
	})
}

// sharedLoops says whether all iterations of a loop have the same variables,
// as before language version 1.22.
func (in *interp) sharedLoops() bool {
	return version.Compare(in.info().FileVersions[in.fr.own.file], "go1.22") < 0
}

// loop handles labels, break and continue around a loop driver.
func (in *interp) loop(label string, drive func(run func(func() ctl) (ctl, bool)) (ctl, bool)) ctl {
	fr := in.fr
	l := &loop{}
	maybe, tctl, partial := in.maybe, in.tctl, fr.partial
	fr.loops = append(fr.loops, l)
	run := func(body func() ctl) (ctl, bool) {
		c := body()
		mine := fr.label == "" || fr.label == label
		switch c {
		case cBreak:
			if mine {
				fr.label = ""
				return cNext, true
			}
			return cBreak, true
		case cContinue:
			if mine {
				fr.label = ""
				return cNext, false
			}
			return cContinue, true
		case cNext:
			return cNext, false
		}
		return c, true
	}
	c, _ := drive(run)
	fr.loops = fr.loops[:len(fr.loops)-1]
	if l.partial {
		in.havocSince(l.mark, false)
		if fr.partial == partial {
			in.maybe, in.tctl = maybe, tctl
		}
	}
	return c
}

// fuzzyLoop covers a loop whose iteration count is unknown: whatever the body
// writes is unknown, both inside and after it.
func (in *interp) fuzzyLoop(taint bool, body func() ctl) ctl {
	written := map[*cell]bool{}
	for round := 0; round < 4; round++ {
		mark := in.mark()
		c := in.branch(taint, body, func() ctl { return cNext })
		if c != cNext && c != cBreak && c != cContinue {
			return c
		}
		grew := false
		for i := mark; i < len(in.log); i++ {
			if !written[in.log[i].c] {
				written[in.log[i].c] = true
				grew = true
			}
		}
		in.havocSince(mark, taint)
		if !grew {
			break
		}
	}
	return cNext
}

func (in *interp) rangeLoop(s *ast.RangeStmt, e *env) ctl {
	label := in.labelFor
	in.labelFor = ""
	x := in.eval(s.X, e)
	if _, arr := arrayOf(x.t); arr && s.Value != nil {
		x = copyVal(x) // the loop goes over a copy of the array
	}
	vars := map[types.Object]*cell{}
	bind := func(ne *env, k, v val) {
		for i, lhs := range []ast.Expr{s.Key, s.Value} {
			if lhs == nil {
				continue
			}
			w := k
			if i == 1 {
				w = v
			}
			if id, ok := lhs.(*ast.Ident); ok && id.Name == "_" {
				continue
			}
			if s.Tok == token.DEFINE {
				if o := in.info().Defs[lhs.(*ast.Ident)]; o != nil {
					w = copyVal(in.convert(w, o.Type()))
					if vars[o] == nil || !in.sharedLoops() {
						vars[o] = &cell{w}
					} else {
						in.put(vars[o], w)
					}
					ne.m[o] = vars[o]
				}
			} else {
				in.storeAt(in.place(lhs, e), w, lhs, e)
			}
		}
	}
	keyT, valT := in.rangeTypes(s)
	inTest := in.fr.own != nil && in.fr.own.test
	return in.loop(label, func(run func(func() ctl) (ctl, bool)) (ctl, bool) {
		iter := func(i int, k, v val) (ctl, bool) {
			in.tick()
			ne := newEnv(e)
			bind(ne, k, v)
			if inTest {
				in.kase = append(in.kase, rowName(i, v))
			}
			c, stop := run(func() ctl { return in.block(s.Body.List, ne) })
			if inTest {
				in.kase = in.kase[:len(in.kase)-1]
			}
			return c, stop
		}
		t := x.taint
		switch r := x.ref.(type) {
		case *sliceV:
			for i := 0; i < r.len; i++ {
				if c, stop := iter(i, intV(int64(i)).withT(t), r.a[r.off+i].v.withT(t)); stop {
					return c, true
				}
			}
			return cNext, true
		case *mapV:
			if md, ok := r.c.v.ref.(*mapData); ok {
				if len(md.keys) > 1 {
					in.unordered = true
					if in.reverse {
						md = &mapData{keys: slices.Clone(md.keys), m: md.m}
						slices.Reverse(md.keys)
					}
				}
				for i, k := range append([]string{}, md.keys...) {
					now, known := r.c.v.ref.(*mapData)
					if !known {
						return in.fuzzyLoop(t, func() ctl {
							ne := newEnv(e)
							bind(ne, unknown(keyT).withT(t), unknown(valT).withT(t))
							return in.block(s.Body.List, ne)
						}), true
					}
					ent, has := now.m[k]
					if !has {
						continue // removed before it was reached
					}
					if c, stop := iter(i, ent[0].withT(t), ent[1].withT(t)); stop {
						return c, true
					}
				}
				return cNext, true
			}
		}
		if x.k == kNil {
			return cNext, true
		}
		if str, ok := x.asStr(); ok {
			for i, ch := range str {
				if c, stop := iter(i, intV(int64(i)).withT(t), constV(constant.MakeInt64(int64(ch)), types.Typ[types.Rune]).withT(t)); stop {
					return c, true
				}
			}
			return cNext, true
		}
		if n, ok := x.asInt(); ok {
			for i := 0; i < n; i++ {
				if c, stop := iter(i, constV(constant.MakeInt64(int64(i)), keyT).withT(t), unknown(nil)); stop {
					return c, true
				}
			}
			return cNext, true
		}
		if x.k == kFunc || (s.X != nil && isFuncType(in.typeOf(s.X))) {
			in.loseFunc(x)
		}
		return in.fuzzyLoop(x.taint, func() ctl {
			ne := newEnv(e)
			bind(ne, unknown(keyT).withT(t), unknown(valT).withT(t))
			return in.block(s.Body.List, ne)
		}), true
	})
}

func isFuncType(t types.Type) bool {
	if t == nil {
		return false
	}
	_, ok := t.Underlying().(*types.Signature)
	return ok
}

func (in *interp) rangeTypes(s *ast.RangeStmt) (k, v types.Type) {
	at := func(x ast.Expr) types.Type {
		if x == nil {
			return nil
		}
		if id, ok := x.(*ast.Ident); ok {
			if o := in.info().Defs[id]; o != nil {
				return o.Type()
			}
		}
		return in.typeOf(x)
	}
	return at(s.Key), at(s.Value)
}

// rowName identifies a table row by position and by a name-like field.
func rowName(i int, v val) string {
	name := "row " + strconv.Itoa(i+1)
	if v.k == kPtr {
		v = v.ref.(*cell).v
	}
	if v.k != kStruct {
		return name
	}
	st, ok := v.t.Underlying().(*types.Struct)
	if !ok {
		return name
	}
	for j, c := range v.ref.(*structV).f {
		if j >= st.NumFields() {
			break
		}
		switch strings.ToLower(st.Field(j).Name()) {
		case "name", "desc", "description", "title", "label", "testname", "caption":
			if s, ok := c.v.asStr(); ok && s != "" {
				return name + " (" + strconv.Quote(s) + ")"
			}
		}
	}
	return name
}

func (in *interp) switchStmt(s *ast.SwitchStmt, e *env) ctl {
	e = newEnv(e)
	label := in.labelFor
	if s.Init != nil {
		if c := in.stmt(s.Init, e); c != cNext {
			return c
		}
	}
	tag := boolV(true)
	if s.Tag != nil {
		tag = in.eval(s.Tag, e)
	}
	in.labelFor = label
	hit := func(c *ast.CaseClause) val {
		out := boolV(false)
		for _, x := range c.List {
			var v val
			if s.Tag == nil {
				v = in.eval(x, e)
			} else {
				y := in.eval(x, e)
				v = triVal(equal(tag, y, false, 6), deepTaint(tag) || deepTaint(y))
			}
			if b, ok := v.asBool(); ok && b {
				return v
			} else if !ok {
				out = v.withT(out.taint)
			} else if v.taint {
				out.taint = true
			}
		}
		return out
	}
	return in.breakable(func() ctl { return in.clauses(s.Body.List, 0, hit, nil, e) })
}

// clauses tries each case in order; def is the default clause seen so far.
func (in *interp) clauses(list []ast.Stmt, i int, hit func(*ast.CaseClause) val, bind func(*ast.CaseClause, *env), e *env) ctl {
	body := func(j int) ctl {
		fell := false
		for ; j < len(list); j++ {
			c := list[j].(*ast.CaseClause)
			if st := in.sites[c]; st != nil && fell {
				if in.back(st) {
					in.hits++
					continue // the clause above fell into the one after this
				}
				in.see(st, boolV(true), boolV(false), e)
			}
			fell = false
			ne := newEnv(e)
			if bind != nil {
				bind(c, ne)
			}
			r := in.block(c.Body, ne)
			if n := len(c.Body); r == cNext && n > 0 {
				if b, ok := c.Body[n-1].(*ast.BranchStmt); ok && b.Tok == token.FALLTHROUGH {
					fell = true
					continue
				}
			}
			return r
		}
		return cNext
	}
	for ; i < len(list); i++ {
		c := list[i].(*ast.CaseClause)
		if c.List == nil {
			continue
		}
		v := hit(c)
		if st := in.sites[c]; st != nil {
			if in.back(st) {
				in.hits++
				if b, ok := v.asBool(); !ok || b {
					in.shadow(func() { body(i) })
					in.tctl++
				}
				continue
			}
			in.see(st, v, boolV(false), e)
		}
		if b, ok := v.asBool(); ok {
			if v.taint {
				in.tctl++
			}
			if b && v.taint {
				d := decided{fr: in.fr, e: e, truth: true}
				if len(c.List) == 1 && bind == nil && in.boolean(c.List[0]) {
					d.x = c.List[0]
				}
				in.decided = append(in.decided, d)
				r := body(i)
				in.decided = in.decided[:len(in.decided)-1]
				return r
			}
			if b {
				return body(i)
			}
			continue
		}
		next := i + 1
		return in.branch(v.taint, func() ctl { return body(i) }, func() ctl { return in.clauses(list, next, hit, bind, e) })
	}
	for j, s := range list {
		c := s.(*ast.CaseClause)
		if c.List == nil {
			if st := in.sites[c]; st != nil {
				if in.back(st) {
					in.hits++
					in.shadow(func() { body(j) })
					in.tctl++
					return cNext
				}
				in.see(st, boolV(true), boolV(false), e)
			}
			return body(j)
		}
	}
	return cNext
}

// boolean reports whether a case is a condition of its own, as in a switch
// without a tag.
func (in *interp) boolean(x ast.Expr) bool {
	tv, ok := in.info().Types[x]
	b, isBasic := orNil(tv.Type).(*types.Basic)
	return ok && tv.Value == nil && isBasic && b.Info()&types.IsBoolean != 0
}

func (in *interp) typeSwitch(s *ast.TypeSwitchStmt, e *env) ctl {
	e = newEnv(e)
	if s.Init != nil {
		if c := in.stmt(s.Init, e); c != cNext {
			return c
		}
	}
	var x ast.Expr
	switch a := s.Assign.(type) {
	case *ast.ExprStmt:
		x = a.X
	case *ast.AssignStmt:
		x = a.Rhs[0]
	}
	v := in.eval(ast.Unparen(x).(*ast.TypeAssertExpr).X, e)
	hit := func(c *ast.CaseClause) val {
		r := no
		for _, t := range c.List {
			if id, ok := t.(*ast.Ident); ok && id.Name == "nil" {
				r = max(r, isNil(v))
				continue
			}
			r = max(r, in.hasType(v, in.typeOf(t)))
		}
		return triVal(r, v.taint)
	}
	bind := func(c *ast.CaseClause, ne *env) {
		if o := in.info().Implicits[c]; o != nil {
			w := v
			if w.k == kUnknown && !types.IsInterface(o.Type()) {
				w.t = o.Type()
				w.nn = false
			}
			ne.m[o] = &cell{w}
		}
	}
	return in.breakable(func() ctl { return in.clauses(s.Body.List, 0, hit, bind, e) })
}

func (in *interp) hasType(v val, t types.Type) tri {
	if t == nil {
		return maybe
	}
	if v.k == kNil {
		return no
	}
	if v.k == kErr || v.k == kUnknown || v.k == kT || v.t == nil || types.IsInterface(v.t) {
		if v.k == kErr && isErrorIface(t) {
			return yes
		}
		if v.k == kErr && in.g.p.list[pkgOf(t)] != nil {
			return no // errors.New and fmt.Errorf never build a module type
		}
		return maybe
	}
	vt := types.Default(v.t)
	if it, ok := t.Underlying().(*types.Interface); ok {
		return triOf(types.Implements(vt, it))
	}
	return triOf(types.Identical(vt, t) || types.TypeString(vt, nil) == types.TypeString(t, nil))
}

func pkgOf(t types.Type) string {
	if n := namedOf(t); n != nil && n.Obj().Pkg() != nil {
		return n.Obj().Pkg().Path()
	}
	return ""
}

func isErrorIface(t types.Type) bool {
	return types.Identical(t.Underlying(), types.Universe.Lookup("error").Type().Underlying())
}

// see records what one evaluation of a changed site observed.
func (in *interp) see(s *site, now, old val, e *env) {
	if in.inOld || in.quiet > 0 || len(in.obs[s]) > 400 {
		return
	}
	o := obs{test: in.test.decl.Name.Name, kase: strings.Join(in.kase, "/"), new: now, old: old}
	r := equal(now, old, true, 8)
	was = nil
	if r == yes && (now.k == kPtr || now.k == kMap || now.k == kSlice) && !sameRef(now.ref, old.ref) {
		r = maybe // equal contents, but another object
	}
	// A call whose answer is unknown but that was surely asked something else
	// does tell old from new.
	if s.kind == siteNewStmt || r == maybe && in.asked {
		r = no
	}
	o.sure = in.maybe == 0 && r != maybe
	o.hit, o.same = r != yes, r
	if x, ok := s.node.(ast.Expr); ok {
		if o.operands = in.before; o.operands == nil {
			o.operands = in.operands(x, e)
		}
	} else if c, ok := s.node.(*ast.CaseClause); ok {
		o.operands = map[string]val{}
		for _, x := range c.List {
			for k, v := range in.operands(x, e) {
				o.operands[k] = v
			}
		}
	}
	in.obs[s] = append(in.obs[s], o)
}

// sameRef says whether two references name the same memory.
func sameRef(a, b any) bool {
	x, ok1 := a.(*sliceV)
	y, ok2 := b.(*sliceV)
	if ok1 && ok2 {
		return x.len == 0 && y.len == 0 || x.len == y.len && x.a[x.off] == y.a[y.off]
	}
	p, ok1 := a.(*mapV)
	q, ok2 := b.(*mapV)
	return a == b || ok1 && ok2 && p.c == q.c
}

// operands lists the non-constant parts of a condition with their values.
func (in *interp) operands(x ast.Expr, e *env) map[string]val {
	out := map[string]val{}
	var walk func(ast.Expr)
	walk = func(x ast.Expr) {
		x = ast.Unparen(x)
		if tv, ok := in.info().Types[x]; ok && (tv.Value != nil || tv.IsNil()) {
			return
		}
		switch y := x.(type) {
		case *ast.BinaryExpr:
			walk(y.X)
			walk(y.Y)
			return
		case *ast.UnaryExpr:
			walk(y.X)
			return
		}
		if len(out) < 6 {
			out[oneLine(text(in.g.p.fset, x))] = in.spec(func() val { return in.eval(x, e) })
		}
	}
	walk(x)
	return out
}
