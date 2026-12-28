package main

// Values of the bounded evaluator. Anything the evaluator cannot establish is
// `unknown`; an unknown value never supports a finding.

import (
	"fmt"
	"go/ast"
	"go/constant"
	"go/token"
	"go/types"
	"math"
	"strings"
)

type kind uint8

const (
	kUnknown kind = iota
	kConst
	kNil
	kStruct
	kSlice
	kMap
	kPtr
	kFunc
	kErr
	kT
	kHost // a standard-library value the evaluator holds as it is, such as a compiled regexp
	kTuple
)

type val struct {
	k     kind
	c     constant.Value
	t     types.Type
	ref   any
	taint bool // may depend on the changed behaviour under study
	nn    bool // unknown, but known not to be nil
	src   string
}

type cell struct{ v val }

type structV struct {
	f   []*cell
	buf *cell     // text accumulated by strings.Builder and bytes.Buffer
	out []*sliceV // what Bytes returned since the last write
}
type sliceV struct {
	a        []*cell
	off, len int
	cap      int
	spare    bool // the real capacity may be larger: how append grows is not specified
}
type mapV struct{ c *cell } // cell holds a val whose ref is *mapData
type mapData struct {
	keys  []string
	m     map[string][2]val
	epoch int // when it was made; 0 when it may be shared
}
type funcV struct {
	fn   *types.Func
	lit  *ast.FuncLit
	u    *unit
	own  *fn
	env  *env
	recv *val
}
type errV struct {
	msg      val
	wrap     []val
	sentinel string // package and name, for an error variable of the standard library
}
type testV struct {
	name  string // the full name, or empty when it is not known
	used  map[string]bool
	clean []val    // functions given to Cleanup
	later []func() // parallel subtests, which run once the test's own body is done
	early bool     // a subtest that did not wait for its parent
}

func unknown(t types.Type) val { return val{k: kUnknown, t: t} }
func constV(c constant.Value, t types.Type) val {
	if c == nil || c.Kind() == constant.Unknown {
		return unknown(t)
	}
	return val{k: kConst, c: c, t: t}
}
func boolV(b bool) val         { return constV(constant.MakeBool(b), types.Typ[types.Bool]) }
func intV(i int64) val         { return constV(constant.MakeInt64(i), types.Typ[types.Int]) }
func strV(s string) val        { return constV(constant.MakeString(s), types.Typ[types.String]) }
func (v val) withT(t bool) val { v.taint = v.taint || t; return v }

func (v val) asBool() (bool, bool) {
	if v.k == kConst && v.c.Kind() == constant.Bool {
		return constant.BoolVal(v.c), true
	}
	return false, false
}
func (v val) asInt() (int, bool) {
	if v.k == kConst && v.c.Kind() == constant.Int {
		i, ok := constant.Int64Val(v.c)
		return int(i), ok
	}
	return 0, false
}
func (v val) asStr() (string, bool) {
	if v.k == kConst && v.c.Kind() == constant.String {
		return constant.StringVal(v.c), true
	}
	return "", false
}

func (v val) show() string {
	switch v.k {
	case kConst:
		s := v.c.ExactString()
		if v.c.Kind() == constant.Float {
			f, _ := constant.Float64Val(v.c)
			s = fmt.Sprint(f)
		}
		if len(s) > 60 {
			s = s[:57] + "..."
		}
		return s
	case kNil:
		return "nil"
	case kErr:
		return "a non-nil error"
	}
	return "?"
}

// work counts values looked at outside the statement loop, so that the step
// limit bounds them too.
var work int

func deepTaint(v val) bool {
	if v.taint {
		return true
	}
	if v.ref == nil {
		return false
	}
	seen := map[any]bool{}
	var walk func(v val) bool
	walk = func(v val) bool {
		work++
		if v.taint {
			return true
		}
		if v.ref == nil {
			return false
		}
		if comparableRef(v.ref) {
			if seen[v.ref] {
				return false
			}
			seen[v.ref] = true
			if len(seen) > 20000 {
				return true // too much to look at: assume dependence
			}
		}
		switch r := v.ref.(type) {
		case *structV:
			for _, c := range r.f {
				if walk(c.v) {
					return true
				}
			}
			return r.buf != nil && r.buf.v.taint
		case *sliceV:
			for i := 0; i < r.len; i++ {
				if walk(r.a[r.off+i].v) {
					return true
				}
			}
		case *mapV:
			return walk(r.c.v)
		case *mapData:
			for _, e := range r.m {
				if e[0].taint || walk(e[1]) {
					return true
				}
			}
		case *cell:
			return walk(r.v)
		case *errV:
			if walk(r.msg) {
				return true
			}
			for _, w := range r.wrap {
				if walk(w) {
					return true
				}
			}
		case *funcV:
			return r.recv != nil && walk(*r.recv)
		case *encV:
			return walk(r.w)
		case *ctxV:
			return walk(r.up) || walk(r.key) || walk(r.v)
		case []val:
			for _, x := range r {
				if walk(x) {
					return true
				}
			}
		}
		return false
	}
	return walk(v)
}

func zero(t types.Type) val {
	if t == nil {
		return unknown(nil)
	}
	if _, ok := types.Unalias(t).(*types.TypeParam); ok {
		return unknown(t)
	}
	switch u := t.Underlying().(type) {
	case *types.Basic:
		switch {
		case u.Info()&types.IsBoolean != 0:
			return constV(constant.MakeBool(false), t)
		case u.Info()&types.IsString != 0:
			return constV(constant.MakeString(""), t)
		case u.Info()&types.IsInteger != 0:
			return constV(constant.MakeInt64(0), t)
		case u.Info()&types.IsFloat != 0:
			return constV(constant.MakeFloat64(0), t)
		case u.Kind() == types.UntypedNil:
			return val{k: kNil}
		}
		return unknown(t)
	case *types.Struct:
		s := &structV{}
		for i := 0; i < u.NumFields(); i++ {
			s.f = append(s.f, &cell{zero(u.Field(i).Type())})
		}
		if isTextBuffer(t) {
			s.buf = &cell{strV("")}
		}
		return val{k: kStruct, t: t, ref: s}
	case *types.Array:
		if u.Len() > 1024 || u.Len() < 0 {
			return unknown(t)
		}
		s := &sliceV{len: int(u.Len()), cap: int(u.Len())}
		for i := 0; i < s.len; i++ {
			s.a = append(s.a, &cell{zero(u.Elem())})
		}
		return val{k: kSlice, t: t, ref: s}
	case *types.Tuple:
		return unknown(t)
	case *types.Interface:
		return val{k: kNil}
	}
	return val{k: kNil, t: t}
}

func isNamed(t types.Type, pkg, name string) bool {
	n := namedOf(t)
	return n != nil && n.Obj().Pkg() != nil && n.Obj().Pkg().Path() == pkg && n.Obj().Name() == name
}

func isTextBuffer(t types.Type) bool {
	return isNamed(t, "strings", "Builder") || isNamed(t, "bytes", "Buffer")
}

// copyVal gives struct and array values their own storage.
func copyVal(v val) val {
	switch r := v.ref.(type) {
	case *structV:
		n := &structV{}
		for _, c := range r.f {
			n.f = append(n.f, &cell{copyVal(c.v.withT(v.taint))})
		}
		if r.buf != nil {
			n.buf = &cell{r.buf.v}
		}
		v.ref = n
	case *sliceV:
		if _, ok := arrayOf(v.t); ok {
			n := &sliceV{len: r.len, cap: r.len}
			for i := 0; i < r.len; i++ {
				n.a = append(n.a, &cell{copyVal(r.a[r.off+i].v.withT(v.taint))})
			}
			v.ref = n
		}
	}
	return v
}

// parts lists the cells a struct or array value is made of.
func parts(v val) []*cell {
	switch r := v.ref.(type) {
	case *structV:
		return r.f
	case *sliceV:
		if _, ok := arrayOf(v.t); ok {
			return r.a[r.off : r.off+r.len]
		}
	}
	return nil
}

func arrayOf(t types.Type) (*types.Array, bool) {
	if t == nil {
		return nil, false
	}
	a, ok := t.Underlying().(*types.Array)
	return a, ok
}

func keyOf(v val) (string, bool) {
	tn := ""
	if v.t != nil {
		tn = types.TypeString(types.Default(v.t), nil)
	}
	switch v.k {
	case kConst:
		return tn + "|" + v.c.ExactString(), true
	case kNil:
		return "nil", true
	case kStruct:
		var b strings.Builder
		for _, c := range v.ref.(*structV).f {
			k, ok := keyOf(c.v)
			if !ok {
				return "", false
			}
			b.WriteString(k + ";")
		}
		return tn + "{" + b.String() + "}", true
	case kPtr:
		return fmt.Sprintf("%p", v.ref), true
	case kErr:
		return fmt.Sprintf("%p", v.ref), true
	}
	return "", false
}

// tri is a three-valued truth.
type tri int8

const (
	no    tri = -1
	maybe tri = 0
	yes   tri = 1
)

func triOf(b bool) tri {
	if b {
		return yes
	}
	return no
}

func triVal(t tri, taint bool) val {
	if t == maybe {
		return unknown(types.Typ[types.Bool]).withT(taint)
	}
	return boolV(t == yes).withT(taint)
}

func isNil(v val) tri {
	switch v.k {
	case kNil:
		return yes
	case kUnknown:
		if v.nn {
			return no
		}
		return maybe
	}
	return no
}

// was holds what the previous version of a changed expression had written, which
// is undone by the time its value is compared with the new one.
var was map[*cell]val

func (c *cell) past() val {
	if v, ok := was[c]; ok {
		return v
	}
	return c.v
}

// equal compares two values, where was applies to b; deep follows pointers,
// slices and maps the way reflect.DeepEqual does. Values of different types are
// never the same.
func equal(a, b val, deep bool, depth int) tri {
	r := sameValue(a, b, deep, depth)
	if r == yes && a.k == b.k && (a.k == kConst || a.k == kStruct || a.k == kSlice || a.k == kMap || a.k == kPtr) &&
		a.t != nil && b.t != nil && isTyped(a.t) && isTyped(b.t) && !types.IsInterface(a.t) && !types.IsInterface(b.t) &&
		!types.Identical(a.t, b.t) && types.TypeString(a.t, nil) != types.TypeString(b.t, nil) {
		return maybe
	}
	return r
}

func sameValue(a, b val, deep bool, depth int) tri {
	work++
	if depth <= 0 {
		return maybe
	}
	na, nb := isNil(a), isNil(b)
	if na == yes || nb == yes {
		if na == yes && nb == yes {
			if deep && a.t != nil && b.t != nil && !types.Identical(a.t, b.t) {
				return maybe
			}
			return yes
		}
		if na == no || nb == no {
			return no
		}
		return maybe
	}
	if a.k == kUnknown || b.k == kUnknown || a.k == kHost || b.k == kHost {
		if s, ok := b.asStr(); ok && s == "" && a.ref == (someText{}) {
			return no
		}
		return maybe
	}
	if deep && a.k == kConst && b.k == kConst && a.t != nil && b.t != nil &&
		!types.Identical(types.Default(a.t), types.Default(b.t)) {
		if isTyped(a.t) && isTyped(b.t) {
			return no
		}
	}
	if a.k != b.k {
		return maybe
	}
	if x, ok := a.ref.([]val); ok && a.k == kTuple {
		y := b.ref.([]val)
		all := yes
		for i := range x {
			if i >= len(y) {
				return maybe
			}
			switch equal(x[i], y[i], deep, depth-1) {
			case no:
				return no
			case maybe:
				all = maybe
			}
		}
		return all
	}
	switch a.k {
	case kConst:
		if a.c.Kind() == constant.Float || b.c.Kind() == constant.Float {
			x, _ := constant.Float64Val(constant.ToFloat(a.c))
			y, _ := constant.Float64Val(constant.ToFloat(b.c))
			return triOf(x == y)
		}
		if a.c.Kind() != b.c.Kind() {
			return maybe
		}
		return triOf(constant.Compare(a.c, token.EQL, b.c))
	case kStruct:
		x, y := a.ref.(*structV), b.ref.(*structV)
		if len(x.f) != len(y.f) {
			return no
		}
		r := yes
		for i := range x.f {
			r = min(r, equal(x.f[i].v, y.f[i].past(), deep, depth-1))
		}
		if x.buf != nil && y.buf != nil {
			r = min(r, equal(x.buf.v, y.buf.past(), deep, depth-1))
		}
		return r
	case kPtr:
		if a.ref == b.ref {
			return yes
		}
		if !deep {
			return no
		}
		return equal(a.ref.(*cell).v, b.ref.(*cell).past(), true, depth-1)
	case kSlice:
		_, arr := arrayOf(a.t)
		if !deep && !arr {
			return maybe
		}
		x, y := a.ref.(*sliceV), b.ref.(*sliceV)
		if x.len != y.len {
			return no
		}
		r := yes
		for i := 0; i < x.len; i++ {
			r = min(r, equal(x.a[x.off+i].v, y.a[y.off+i].past(), deep, depth-1))
		}
		return r
	case kMap:
		x, ok1 := a.ref.(*mapV).c.v.ref.(*mapData)
		y, ok2 := b.ref.(*mapV).c.past().ref.(*mapData)
		if !ok1 || !ok2 || !deep {
			return maybe
		}
		if len(x.m) != len(y.m) {
			return no
		}
		r := yes
		for k, e := range x.m {
			o, ok := y.m[k]
			if !ok {
				return no
			}
			r = min(r, equal(e[1], o[1], true, depth-1))
		}
		return r
	case kErr:
		if sameErr(a, b) {
			return yes
		}
		if deep {
			x, ok1 := a.ref.(*errV).msg.asStr()
			y, ok2 := b.ref.(*errV).msg.asStr()
			if ok1 && ok2 && x != y {
				return no
			}
			return maybe
		}
		if thirdParty(a.ref.(*errV).sentinel) && thirdParty(b.ref.(*errV).sentinel) {
			return maybe // two names may stand for one error
		}
		return no
	}
	return maybe
}

func isTyped(t types.Type) bool {
	b, ok := types.Unalias(t).(*types.Basic)
	return !ok || b.Info()&types.IsUntyped == 0
}

// fit applies the wrap-around or rounding of a sized numeric type.
func fit(c constant.Value, t types.Type) val {
	if c == nil || c.Kind() == constant.Unknown {
		return unknown(t)
	}
	b, ok := t.Underlying().(*types.Basic)
	if !ok {
		return constV(c, t)
	}
	switch {
	case b.Info()&types.IsInteger != 0 && b.Info()&types.IsUntyped == 0:
		i := constant.ToInt(c)
		if i.Kind() != constant.Int {
			return unknown(t)
		}
		lo, hi := intRange(b.Kind())
		if constant.Compare(i, token.LSS, lo) || constant.Compare(i, token.GTR, hi) {
			return unknown(t)
		}
		return constV(i, t)
	case b.Info()&types.IsFloat != 0:
		f, _ := constant.Float64Val(constant.ToFloat(c))
		if b.Kind() == types.Float32 {
			f = float64(float32(f))
		}
		if math.IsInf(f, 0) || math.IsNaN(f) || f == 0 && math.Signbit(f) {
			return unknown(t)
		}
		return constV(constant.MakeFloat64(f), t)
	}
	return constV(c, t)
}

func intRange(k types.BasicKind) (lo, hi constant.Value) {
	bits, signed := 64, true
	switch k {
	case types.Int8:
		bits = 8
	case types.Int16:
		bits = 16
	case types.Int32:
		bits = 32
	case types.Uint8:
		bits, signed = 8, false
	case types.Uint16:
		bits, signed = 16, false
	case types.Uint32:
		bits, signed = 32, false
	case types.Uint, types.Uint64, types.Uintptr:
		signed = false
	}
	one := constant.MakeInt64(1)
	if signed {
		h := constant.Shift(one, token.SHL, uint(bits-1))
		return constant.UnaryOp(token.SUB, h, 0), constant.BinaryOp(h, token.SUB, one)
	}
	return constant.MakeInt64(0), constant.BinaryOp(constant.Shift(one, token.SHL, uint(bits)), token.SUB, one)
}

// stdoutV is os.Stdout, which an Example's output comes from.
type stdoutV struct{}

// someText is all that is known of a text that is not empty.
type someText struct{}
