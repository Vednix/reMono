//! NVIDIA-friendly zero-safe legacy multiplies and root-guarded `FMad` fusion.
//!
//! Where legacy multiplies kept a two-sided `min(|a|, |b|) == 0 ? 0 : a * b`
//! guard around factors that might be non-finite (such as `rsqrt(d)` in vector
//! normalization or reciprocal divisions), this pass:
//! 1. Drops guards when neither factor has an infinity/NaN source within
//!    `NEARBY` hops.
//! 2. For `x * rsqrt(d)` where `d >= 0` is provably non-negative, clamps `d`
//!    once to `f32::MIN_POSITIVE` and drops all per-component guards.
//! 3. When only one factor can be non-finite, moves the zero test onto that
//!    factor (`a * (a == 0 ? 0 : b)`) so the multiply can fuse with a sum.
//! 4. Fuses single-use `a * b ± c` into `dx.op.tertiary.f32(FMad)` outside
//!    exact output cones (`SV_Position`, depth, clip/cull) and outside
//!    `sqrt`/`rsqrt`/`log` argument cones (`ROOT_DEPTH`).

use super::{Attr, Bin, Cast, Inst, Module, Op, Term, TypeDef, V, for_each_operand, pred};

const NEARBY: u32 = 3;
const ROOT_DEPTH: u32 = 12;

impl Module {
    /// Runs NVIDIA legacy-multiply loosening (`which & 1`) and root/exact-guarded
    /// `FMad` fusion (`which & 2`). `exact` lists output signature IDs that must
    /// stay bit-exact.
    pub(crate) fn host_multiplies(&mut self, which: u32, exact: &[u32]) {
        use super::opt::FOLD;
        if which & 1 != 0 && self.loosen_legacy_products() {
            while self.merge(FOLD) {}
            self.drop_dead();
        }
        if which & 2 != 0 && self.fuse_products(exact) {
            self.drop_dead();
        }
    }

    fn named_call(&self, v: V, kind: &str) -> Option<(i64, &[V])> {
        let V::Inst(i) = v else { return None };
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return None;
        };
        let (code, rest) = args.split_first()?;
        self.funcs[*f as usize]
            .name
            .starts_with(kind)
            .then_some((self.int_value(*code)?, rest))
    }

    fn is_float(&self, v: V) -> bool {
        matches!(self.types[self.type_of(v).0 as usize], TypeDef::Float)
    }

    /// Conservatively proves `v >= 0.0` (never negative) within `depth` hops.
    pub(crate) fn never_negative(&self, v: V) -> bool {
        self.never_negative_depth(v, 8)
    }

    fn never_negative_depth(&self, v: V, depth: u32) -> bool {
        if let Some(k) = self.float_k(v) {
            return k >= 0.0;
        }
        let Some(next) = depth.checked_sub(1) else {
            return false;
        };
        let V::Inst(i) = v else { return false };
        match &self.insts[i as usize].op {
            Op::Bin(Bin::Mul, a, b) => {
                *a == *b || (self.never_negative_depth(*a, next) && self.never_negative_depth(*b, next))
            }
            Op::Bin(Bin::Add, a, b) => {
                self.never_negative_depth(*a, next) && self.never_negative_depth(*b, next)
            }
            Op::Select(_, a, b) => {
                self.never_negative_depth(*a, next) && self.never_negative_depth(*b, next)
            }
            Op::Phi(from) => {
                !from.is_empty()
                    && from
                        .iter()
                        .all(|&(x, _)| x == v || self.never_negative_depth(x, next))
            }
            Op::Cast(Cast::UiToFp, _) => true,
            Op::Cast(Cast::Bitcast, x) => self.never_negative_depth(*x, next),
            Op::Call(..) => {
                if let Some((code, args)) = self.named_call(v, "dx.op.unary.") {
                    // 6 = FAbs, 7 = Saturate, 21 = Exp, 24 = Sqrt, 25 = Rsqrt, 22 = Frc
                    matches!(code, 6 | 7 | 21 | 22 | 24 | 25)
                        || (matches!(code, 26..=29)
                            && args.first().is_some_and(|&x| self.never_negative_depth(x, next)))
                } else if let Some((code, args)) = self.named_call(v, "dx.op.binary.") {
                    match code {
                        // 35 = FMax: non-negative if either operand is non-negative
                        35 => args.iter().any(|&x| self.never_negative_depth(x, next)),
                        // 36 = FMin: non-negative if both operands are non-negative
                        36 => args.iter().all(|&x| self.never_negative_depth(x, next)),
                        _ => false,
                    }
                } else if let Some((46, &[a, b, c])) = self.named_call(v, "dx.op.tertiary.") {
                    (a == b || (self.never_negative_depth(a, next) && self.never_negative_depth(b, next)))
                        && self.never_negative_depth(c, next)
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn infinite_nearby(&self, v: V, hops: u32) -> bool {
        if let Some(k) = self.float_k(v) {
            return !k.is_finite();
        }
        let V::Inst(i) = v else { return false };
        let Some(next) = hops.checked_sub(1) else {
            return false;
        };
        match &self.insts[i as usize].op {
            Op::Bin(Bin::SDiv, _, by) => !self.float_k(*by).is_some_and(|k| k.is_normal()),
            Op::Bin(Bin::Add | Bin::Sub | Bin::Mul, a, b) => {
                self.infinite_nearby(*a, next) || self.infinite_nearby(*b, next)
            }
            Op::Select(_, a, b) => self.infinite_nearby(*a, next) || self.infinite_nearby(*b, next),
            Op::Phi(from) => from.iter().any(|&(x, _)| self.infinite_nearby(x, next)),
            Op::Cast(Cast::Bitcast, x) => self.infinite_nearby(*x, hops),
            Op::Call(..) => {
                if let Some((code, args)) = self.named_call(v, "dx.op.unary.") {
                    match code {
                        6 => self.infinite_nearby(args[0], hops),
                        14..=21 | 23..=25 => true,
                        _ => false,
                    }
                } else if let Some((_, args)) = self.named_call(v, "dx.op.tertiary.") {
                    args.iter().any(|&x| self.infinite_nearby(x, next))
                } else if let Some((_, args)) = self.named_call(v, "dx.op.binary.") {
                    args.iter().any(|&x| self.infinite_nearby(x, next))
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn zero_test_asks(&self, cond: V, a: V, b: V) -> Option<(bool, bool)> {
        let V::Inst(i) = cond else { return None };
        match self.insts[i as usize].op {
            Op::Cmp(pred::OEQ, x, zero) if self.float_k(zero) == Some(0.0) => {
                if let Some((36, &[x, y])) = self.named_call(x, "dx.op.binary.") {
                    let of = |v: V| match self.named_call(v, "dx.op.unary.") {
                        Some((6, &[x])) => x,
                        _ => v,
                    };
                    let (x, y) = (of(x), of(y));
                    return ((x, y) == (a, b) || (x, y) == (b, a)).then_some((true, true));
                }
                let x = match self.named_call(x, "dx.op.unary.") {
                    Some((6, &[x])) => x,
                    _ => x,
                };
                match (x == a, x == b) {
                    (false, false) => None,
                    asked => Some(asked),
                }
            }
            Op::Bin(Bin::Or, p, q) => {
                let (p, q) = (self.zero_test_asks(p, a, b)?, self.zero_test_asks(q, a, b)?);
                Some((p.0 || q.0, p.1 || q.1))
            }
            _ => None,
        }
    }

    fn legacy_product(&self, i: u32) -> Option<(V, V, bool, bool)> {
        let Op::Select(cond, zero, V::Inst(product)) = self.insts[i as usize].op else {
            return None;
        };
        if self.float_k(zero) != Some(0.0)
            || !matches!(self.types[self.insts[i as usize].ty.0 as usize], TypeDef::Float)
        {
            return None;
        }
        let Op::Bin(Bin::Mul, a, b) = self.insts[product as usize].op else {
            return None;
        };
        let (asks_a, asks_b) = self.zero_test_asks(cond, a, b)?;
        Some((a, b, asks_a, asks_b))
    }

    fn root_of_square(&self, v: V) -> Option<V> {
        match self.named_call(v, "dx.op.unary.") {
            Some((25, &[d])) if self.is_float(v) && self.never_negative(d) => Some(d),
            _ => None,
        }
    }

    fn loosen_legacy_products(&mut self) -> bool {
        let mut changed = false;
        let mut roots: super::FxHashMap<u32, u32> = Default::default();
        for b in 0..self.blocks.len() {
            let body = std::mem::take(&mut self.blocks[b].body);
            let mut out = Vec::with_capacity(body.len());
            for i in body {
                if let Some((x, y, asks_x, asks_y)) = self.legacy_product(i) {
                    let (far_x, far_y) = (
                        asks_y && self.infinite_nearby(x, NEARBY),
                        asks_x && self.infinite_nearby(y, NEARBY),
                    );
                    let ty = self.insts[i as usize].ty;
                    if !(far_x && far_y) {
                        let (near, mut far) = if far_x { (y, x) } else { (x, y) };
                        if let (V::Inst(root), Some(d)) = (far, self.root_of_square(far)) {
                            let new = *roots.entry(root).or_insert(self.insts.len() as u32);
                            if new as usize == self.insts.len() {
                                let Op::Call(unary, args) = self.insts[root as usize].op.clone() else {
                                    unreachable!()
                                };
                                let (float, int) = (self.float(), self.int(32));
                                let of = self.func_ty(float, vec![int, float, float]);
                                self.ptr(of);
                                let binary = self.function("dx.op.binary.f32", of, Some(Attr::ReadNone), false);
                                let (V::Func(binary), max, least) =
                                    (binary, self.i32(35), self.f32(f32::MIN_POSITIVE.to_bits()))
                                else {
                                    unreachable!()
                                };
                                self.insts.push(Inst {
                                    ty: float,
                                    op: Op::Call(unary, vec![args[0], V::Inst(new + 1)]),
                                });
                                self.insts.push(Inst {
                                    ty: float,
                                    op: Op::Call(binary, vec![max, d, least]),
                                });
                            }
                            far = V::Inst(new);
                        } else if far_x || far_y {
                            let zero = self.f32(0);
                            let i1 = self.int(1);
                            let test = self.insts.len() as u32;
                            self.insts.push(Inst { ty: i1, op: Op::Cmp(pred::OEQ, near, zero) });
                            self.insts.push(Inst { ty, op: Op::Select(V::Inst(test), zero, far) });
                            out.extend([test, test + 1]);
                            far = V::Inst(test + 1);
                        }
                        self.insts[i as usize].op = Op::Bin(Bin::Mul, near, far);
                        changed = true;
                    }
                }
                out.push(i);
            }
            self.blocks[b].body = out;
        }
        if !roots.is_empty() {
            for blk in &mut self.blocks {
                let beside = |i: &u32| roots.get(i).map(|&new| [new + 1, new]).into_iter().flatten();
                blk.body = blk.body.iter().flat_map(|i| std::iter::once(*i).chain(beside(i))).collect();
            }
        }
        changed
    }

    fn mark_cone(&self, seeds: &[V], depth: u32, cone: &mut [bool]) {
        let mut left = vec![0u32; self.insts.len()];
        let mut work: Vec<(u32, u32)> = Vec::new();
        let mark = |v: V, d: u32, left: &mut [u32], work: &mut Vec<(u32, u32)>| {
            if let V::Inst(i) = v
                && d > left[i as usize]
            {
                left[i as usize] = d;
                work.push((i, d));
            }
        };
        for &v in seeds {
            mark(v, depth, &mut left, &mut work);
        }
        let mut stores_seen = false;
        while let Some((i, d)) = work.pop() {
            cone[i as usize] = true;
            if d < left[i as usize] {
                continue;
            }
            let next = if depth == u32::MAX { d } else { d - 1 };
            if matches!(self.insts[i as usize].op, Op::Load(..)) && depth == u32::MAX && !stores_seen {
                stores_seen = true;
                for &s in self.blocks.iter().flat_map(|b| &b.body) {
                    if let Op::Store(_, val) = self.insts[s as usize].op {
                        mark(val, next, &mut left, &mut work);
                    }
                }
            }
            if next > 0 {
                for_each_operand(&self.insts[i as usize].op, |v| mark(v, next, &mut left, &mut work));
            }
        }
    }

    fn fuse_products(&mut self, exact: &[u32]) -> bool {
        let (mut seeds, mut roots) = (Vec::new(), Vec::new());
        let mut uses = vec![0u32; self.insts.len()];
        for blk in &self.blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(u) = v {
                        uses[u as usize] += 1;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(c), ..)) = blk.term {
                uses[c as usize] += 1;
            }
            for &i in &blk.body {
                if let Some((23..=25, &[x])) = self.named_call(V::Inst(i), "dx.op.unary.") {
                    roots.push(x);
                }
                for kind in ["dx.op.storeOutput.", "dx.op.storeVertexOutput."] {
                    if let Some((_, args)) = self.named_call(V::Inst(i), kind)
                        && args.len() > 3
                        && self
                            .int_value(args[0])
                            .is_none_or(|id| exact.iter().any(|&e| i64::from(e) == id))
                    {
                        seeds.push(args[3]);
                    }
                }
            }
        }
        let mut apart = vec![false; self.insts.len()];
        self.mark_cone(&seeds, u32::MAX, &mut apart);
        self.mark_cone(&roots, ROOT_DEPTH, &mut apart);
        let mut plan = Vec::new();
        for &i in self.blocks.iter().flat_map(|b| &b.body) {
            let Op::Bin(op @ (Bin::Add | Bin::Sub), x, y) = self.insts[i as usize].op else {
                continue;
            };
            if apart[i as usize]
                || !self.is_float(V::Inst(i))
                || self.float_k(x) == Some(0.0)
                || self.float_k(y) == Some(0.0)
            {
                continue;
            }
            let product = |v: V| {
                let V::Inst(p) = v else { return None };
                match self.insts[p as usize].op {
                    Op::Bin(Bin::Mul, a, b) if uses[p as usize] == 1 => Some((a, b)),
                    _ => None,
                }
            };
            if let Some((a, b)) = product(y) {
                plan.push((i, a, b, x, op == Bin::Sub, false));
            } else if let Some((a, b)) = product(x) {
                plan.push((i, a, b, y, false, op == Bin::Sub));
            }
        }
        if plan.is_empty() {
            return false;
        }
        let (float, int) = (self.float(), self.int(32));
        let ty = self.func_ty(float, vec![int, float, float, float]);
        self.ptr(ty);
        let V::Func(fmad) = self.function("dx.op.tertiary.f32", ty, Some(Attr::ReadNone), false) else {
            return false;
        };
        let (code, turn) = (self.i32(46), self.f32(0x8000_0000));
        let mut before: super::FxHashMap<u32, u32> = Default::default();
        for (i, a, b, c, minus_product, minus_c) in plan {
            let (mut a, mut c) = (a, c);
            if minus_product || minus_c {
                let of = if minus_product { &mut a } else { &mut c };
                let n = self.insts.len() as u32;
                self.insts.push(Inst { ty: float, op: Op::Bin(Bin::Sub, turn, *of) });
                *of = V::Inst(n);
                before.insert(i, n);
            }
            self.insts[i as usize].op = Op::Call(fmad, vec![code, a, b, c]);
        }
        for blk in &mut self.blocks {
            if blk.body.iter().any(|i| before.contains_key(i)) {
                blk.body = blk
                    .body
                    .iter()
                    .flat_map(|i| before.get(i).copied().into_iter().chain([*i]))
                    .collect();
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::shader::Shader;

    fn loaded(s: &mut Shader, row: u32) -> V {
        let (b, h, r) = (s.entry, s.root_cbv_handle(0), s.m.i32(row));
        let load = s.op(b, "cbufferLoadLegacy.i32", Attr::ReadOnly, s.t.cbuf_ret, 59, &[h, r]);
        let word = s.m.extract(b, load, 0);
        s.m.cast(b, Cast::Bitcast, word, s.t.f32)
    }

    fn unary(s: &mut Shader, code: u32, x: V) -> V {
        s.op(s.entry, "unary.f32", Attr::ReadNone, s.t.f32, code, &[x])
    }

    fn legacy(s: &mut Shader, a: V, b: V) -> V {
        let at = s.entry;
        let product = s.m.bin(at, Bin::Mul, a, b);
        let (aa, bb) = (unary(s, 6, a), unary(s, 6, b));
        let least = s.op(at, "binary.f32", Attr::ReadNone, s.t.f32, 36, &[aa, bb]);
        let zero = s.m.f32(0);
        let test = s.m.cmp(at, pred::OEQ, least, zero);
        s.m.select(at, test, zero, product)
    }

    fn output(s: &mut Shader, id: u32, v: V) {
        let (id, zero, col) = (s.m.i32(id), s.m.i32(0), s.m.i8(0));
        s.op(s.entry, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &[id, zero, col, v]);
    }

    fn done(mut s: Shader, which: u32, exact: &[u32]) -> Shader {
        s.m.terminate(s.entry, Term::Ret);
        s.m.host_multiplies(which, exact);
        s
    }

    fn counts(s: &Shader) -> (usize, usize, usize) {
        let body: Vec<u32> = s.m.blocks.iter().flat_map(|b| b.body.iter().copied()).collect();
        let of = |f: &dyn Fn(&Op) -> bool| body.iter().filter(|&&i| f(&s.m.insts[i as usize].op)).count();
        let fmads = body
            .iter()
            .filter(|&&i| s.m.named_call(V::Inst(i), "dx.op.tertiary.").is_some_and(|(c, _)| c == 46));
        (of(&|op| matches!(op, Op::Select(..))), of(&|op| matches!(op, Op::Cmp(..))), fmads.count())
    }

    #[test]
    fn numbers_from_memory_need_no_zero_test() {
        let mut s = Shader::new(false);
        let (a, b) = (loaded(&mut s, 0), loaded(&mut s, 1));
        let v = legacy(&mut s, a, b);
        output(&mut s, 0, v);
        assert_eq!(counts(&done(s, 1, &[])), (0, 0, 0));
    }

    #[test]
    fn a_factor_that_can_be_infinite_is_zeroed_by_the_other_one() {
        for turned in [false, true] {
            let mut s = Shader::new(false);
            let (a, b) = (loaded(&mut s, 0), loaded(&mut s, 1));
            let root = unary(&mut s, 25, b);
            let v = if turned { legacy(&mut s, root, a) } else { legacy(&mut s, a, root) };
            output(&mut s, 0, v);
            let s = done(s, 1, &[]);
            assert_eq!(counts(&s), (1, 1, 0));
            let select = s.m.blocks[0].body.iter().find_map(|&i| match s.m.insts[i as usize].op {
                Op::Select(test, zero, x) => Some((test, zero, x)),
                _ => None,
            });
            let (V::Inst(test), zero, x) = select.unwrap() else { panic!() };
            assert_eq!((x, s.m.float_k(zero)), (root, Some(0.0)));
            assert!(matches!(s.m.insts[test as usize].op, Op::Cmp(pred::OEQ, x, _) if x == a));
        }
    }

    #[test]
    fn a_normalized_vector_asks_once() {
        let mut s = Shader::new(false);
        let v = [0, 1, 2].map(|row| loaded(&mut s, row));
        let mut d = s.m.bin(s.entry, Bin::Mul, v[0], v[0]);
        for x in &v[1..] {
            let square = s.m.bin(s.entry, Bin::Mul, *x, *x);
            d = s.m.bin(s.entry, Bin::Add, d, square);
        }
        let root = unary(&mut s, 25, d);
        for (k, x) in v.into_iter().enumerate() {
            let v = legacy(&mut s, x, root);
            output(&mut s, k as u32, v);
        }
        let s = done(s, 1, &[]);
        assert_eq!(counts(&s), (0, 0, 0));
        let calls = |kind, code| {
            s.m.blocks[0]
                .body
                .iter()
                .filter(|&&i| s.m.named_call(V::Inst(i), kind).is_some_and(|(c, _)| c == code))
                .count()
        };
        assert_eq!((calls("dx.op.unary.", 25), calls("dx.op.binary.", 35)), (1, 1));
    }

    #[test]
    fn two_factors_that_can_be_infinite_keep_both_tests() {
        let mut s = Shader::new(false);
        let (a, b) = (loaded(&mut s, 0), loaded(&mut s, 1));
        let (a, b) = (unary(&mut s, 23, a), unary(&mut s, 25, b));
        let v = legacy(&mut s, a, b);
        output(&mut s, 0, v);
        assert_eq!(counts(&done(s, 3, &[])), (1, 1, 0));
    }

    #[test]
    fn a_sum_takes_its_product_in_but_not_for_a_position_or_a_root() {
        let sum = |s: &mut Shader, op: Bin, product_first: bool| {
            let (a, b, c) = (loaded(s, 0), loaded(s, 1), loaded(s, 2));
            let p = s.m.bin(s.entry, Bin::Mul, a, b);
            if product_first { s.m.bin(s.entry, op, p, c) } else { s.m.bin(s.entry, op, c, p) }
        };
        for (op, first) in [(Bin::Add, true), (Bin::Add, false), (Bin::Sub, true), (Bin::Sub, false)] {
            let mut s = Shader::new(false);
            let v = sum(&mut s, op, first);
            output(&mut s, 0, v);
            assert_eq!(counts(&done(s, 2, &[])).2, 1, "colour");
            let mut s = Shader::new(false);
            let v = sum(&mut s, op, first);
            output(&mut s, 0, v);
            assert_eq!(counts(&done(s, 2, &[0])).2, 0, "position");
            let mut s = Shader::new(false);
            let v = sum(&mut s, op, first);
            let v = unary(&mut s, 24, v);
            output(&mut s, 0, v);
            assert_eq!(counts(&done(s, 2, &[])).2, 0, "under root");
        }
    }

    #[test]
    fn a_product_read_twice_stays() {
        let mut s = Shader::new(false);
        let (a, b, c) = (loaded(&mut s, 0), loaded(&mut s, 1), loaded(&mut s, 2));
        let p = s.m.bin(s.entry, Bin::Mul, a, b);
        let v = s.m.bin(s.entry, Bin::Add, p, c);
        output(&mut s, 0, v);
        output(&mut s, 1, p);
        assert_eq!(counts(&done(s, 2, &[])).2, 0);
    }
}
