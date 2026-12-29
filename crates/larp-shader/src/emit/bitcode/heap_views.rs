//! Raw buffer SRVs accessed via an unbounded descriptor table over the view heap (`space 4`).
//!
//! On NVIDIA GPUs, reading a raw buffer through `createHandleFromHeap` runs ~2–2.5×
//! slower than reading the exact same descriptor slot through an unbounded descriptor
//! table starting at the bound view heap's base. For the measured heavy raw-buffer
//! shaders (`costly::views_from_table`), this pass rewrites read-only raw buffer heap
//! handles (`ResourceProperties` `(11, 0)`) to `createHandleFromBinding` against
//! `t0..unbounded, space 4` and hoists identical uniform handles across branches to
//! their dominator LCA.

use super::{Attr, Bin, FxHashMap, Inst, Module, Op, V};

impl Module {
    /// Rewrites raw SRV heap handles (`raw` properties aggregate) to `createHandleFromBinding`
    /// over `bind` (`space 4`). Returns `true` if at least one handle was rewritten.
    pub(crate) fn raw_views_from_table(&mut self, raw: V, bind: V, handle: super::Ty) -> bool {
        let named = |m: &Self, v: V, name: &str| -> Option<Vec<V>> {
            let V::Inst(i) = v else { return None };
            let Op::Call(f, args) = &m.insts[i as usize].op else {
                return None;
            };
            (m.funcs[*f as usize].name == name).then(|| args.clone())
        };
        let mut plan = Vec::new();
        for &i in self.blocks.iter().flat_map(|b| &b.body) {
            let Some(note) = named(self, V::Inst(i), "dx.op.annotateHandle") else {
                continue;
            };
            if note.get(2) != Some(&raw) {
                continue;
            }
            if let Some(&[_, index, sampler, apart]) =
                named(self, note[1], "dx.op.createHandleFromHeap").as_deref()
                && self.int_value(sampler) == Some(0)
            {
                plan.push((i, index, apart));
            }
        }
        if plan.is_empty() {
            return false;
        }
        let (int, bit, bound) = (self.int(32), self.int(1), self.type_of(bind));
        let ty = self.func_ty(handle, vec![int, bound, int, bit]);
        self.ptr(ty);
        let V::Func(make) = self.function("dx.op.createHandleFromBinding", ty, Some(Attr::ReadNone), false) else {
            return false;
        };
        let code = self.i32(217);
        let mut before: FxHashMap<u32, u32> = Default::default();
        for (i, index, apart) in plan {
            let n = self.insts.len() as u32;
            self.insts.push(Inst { ty: handle, op: Op::Call(make, vec![code, bind, index, apart]) });
            if let Op::Call(_, args) = &mut self.insts[i as usize].op {
                args[1] = V::Inst(n);
            }
            before.insert(i, n);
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
        self.share_views(bind);
        self.drop_dead();
        true
    }

    fn share_views(&mut self, bind: V) {
        let tree = self.dominator_tree();
        let mut place = vec![(usize::MAX, 0usize); self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            for (k, &i) in blk.phis.iter().chain(&blk.body).enumerate() {
                place[i as usize] = (b, k);
            }
        }
        let mut numbers = Numbers::default();
        let mut takes: std::collections::BTreeMap<u32, Vec<u32>> = Default::default();
        let mut reads: FxHashMap<u32, Vec<usize>> = Default::default();
        for (b, blk) in self.blocks.iter().enumerate() {
            for &i in &blk.body {
                let Op::Call(f, args) = &self.insts[i as usize].op else {
                    continue;
                };
                let name = self.funcs[*f as usize].name.as_str();
                if name == "dx.op.createHandleFromBinding" && args[1] == bind && self.int_value(args[3]) == Some(0) {
                    let n = numbers.of(self, args[2]);
                    takes.entry(n).or_default().push(i);
                } else if name.starts_with("dx.op.cbufferLoadLegacy") {
                    let n = numbers.of(self, args[1]);
                    reads.entry(n).or_default().push(b);
                }
            }
        }
        let mut now: FxHashMap<u32, u32> = Default::default();
        for takes in takes.into_values().filter(|t| t.len() > 1) {
            let mut at = place[takes[0] as usize].0;
            if at == usize::MAX
                || takes
                    .iter()
                    .any(|&i| tree.idom.get(place[i as usize].0).is_none_or(|&d| d == usize::MAX))
            {
                continue;
            }
            for &i in &takes[1..] {
                at = tree.common(at, place[i as usize].0);
            }
            let first = takes
                .iter()
                .copied()
                .filter(|&i| place[i as usize].0 == at)
                .min_by_key(|&i| place[i as usize].1);
            let shared = match first {
                Some(i) => i,
                None => {
                    let mut made = Vec::new();
                    if !self.can_make(takes[0], at, &tree, &place, &mut numbers, &reads, 0) {
                        continue;
                    }
                    let V::Inst(i) = self.make_at(takes[0], at, &tree, &place, &mut made) else {
                        continue;
                    };
                    self.blocks[at].body.extend(made.iter().map(|&(_, n)| n));
                    i
                }
            };
            now.extend(takes.iter().filter(|&&i| i != shared).map(|&i| (i, shared)));
        }
        if !now.is_empty() {
            for inst in &mut self.insts {
                super::opt::map_operands(&mut inst.op, |v| match v {
                    V::Inst(i) => V::Inst(now.get(&i).copied().unwrap_or(i)),
                    v => v,
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn can_make(
        &self,
        i: u32,
        at: usize,
        tree: &super::opt::Tree,
        place: &[(usize, usize)],
        numbers: &mut Numbers,
        reads: &FxHashMap<u32, Vec<usize>>,
        depth: u32,
    ) -> bool {
        if place.get(i as usize).is_some_and(|p| p.0 != usize::MAX && tree.dominates(p.0, at)) {
            return true;
        }
        let op = &self.insts[i as usize].op;
        if depth > 12 || !Numbers::known(self, op) {
            return false;
        }
        if let Op::Call(f, args) = op
            && self.funcs[*f as usize].name.starts_with("dx.op.cbufferLoadLegacy")
        {
            let n = numbers.of(self, args[1]);
            if !reads.get(&n).is_some_and(|r| r.iter().any(|&b| tree.dominates(b, at))) {
                return false;
            }
        }
        let mut good = true;
        super::for_each_operand(op, |v| {
            if let V::Inst(i) = v {
                good = good && self.can_make(i, at, tree, place, numbers, reads, depth + 1);
            }
        });
        good
    }

    fn make_at(
        &mut self,
        i: u32,
        at: usize,
        tree: &super::opt::Tree,
        place: &[(usize, usize)],
        made: &mut Vec<(u32, u32)>,
    ) -> V {
        if place.get(i as usize).is_some_and(|p| p.0 != usize::MAX && tree.dominates(p.0, at)) {
            return V::Inst(i);
        }
        if let Some(&(_, n)) = made.iter().find(|m| m.0 == i) {
            return V::Inst(n);
        }
        let Inst { ty, mut op } = self.insts[i as usize].clone();
        super::opt::map_operands(&mut op, |v| match v {
            V::Inst(i) => self.make_at(i, at, tree, place, made),
            v => v,
        });
        let n = self.insts.len() as u32;
        self.insts.push(Inst { ty, op });
        made.push((i, n));
        V::Inst(n)
    }
}

#[derive(Default)]
struct Numbers {
    of: FxHashMap<V, u32>,
    made: FxHashMap<String, u32>,
}

impl Numbers {
    fn known(m: &Module, op: &Op) -> bool {
        match op {
            Op::Bin(b, ..) => matches!(
                b,
                Bin::Add | Bin::Sub | Bin::Mul | Bin::And | Bin::Or | Bin::Xor | Bin::Shl | Bin::LShr | Bin::AShr
            ),
            Op::Cast(..) | Op::Cmp(..) | Op::Select(..) | Op::Extract(..) => true,
            Op::Call(f, _) => {
                let name = m.funcs[*f as usize].name.as_str();
                name.starts_with("dx.op.cbufferLoadLegacy")
                    || name.starts_with("dx.op.binary.")
                    || matches!(name, "dx.op.createHandleFromBinding" | "dx.op.annotateHandle")
            }
            _ => false,
        }
    }

    fn of(&mut self, m: &Module, v: V) -> u32 {
        if let Some(&n) = self.of.get(&v) {
            return n;
        }
        let mut key = format!("{v:?}");
        if let V::Inst(i) = v
            && Self::known(m, &m.insts[i as usize].op)
        {
            let mut parts = Vec::new();
            super::for_each_operand(&m.insts[i as usize].op, |v| parts.push(v));
            let parts: Vec<u32> = parts.into_iter().map(|v| self.of(m, v)).collect();
            let mut op = m.insts[i as usize].op.clone();
            super::opt::map_operands(&mut op, |_| V::Const(0));
            key = format!("{op:?} {:?} {parts:?}", m.insts[i as usize].ty);
        }
        let next = self.made.len() as u32;
        let n = *self.made.entry(key).or_insert(next);
        self.of.insert(v, n);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::bitcode::{Term, pred};
    use crate::emit::shader::{HEAP_VIEWS_SPACE, Shader};

    fn views(s: &mut Shader) -> [Vec<(V, bool)>; 2] {
        s.m.terminate(s.entry, Term::Ret);
        let raw = [s.m.i32(11), s.m.i32(0)];
        let raw = s.m.aggregate(s.t.props, &raw);
        let bind = [s.m.i32(0), s.m.i32(u32::MAX), s.m.i32(HEAP_VIEWS_SPACE), s.m.i8(0)];
        let bind = s.m.aggregate(s.t.bind, &bind);
        s.m.raw_views_from_table(raw, bind, s.t.handle);
        ["dx.op.createHandleFromHeap", "dx.op.createHandleFromBinding"].map(|name| {
            s.m.blocks
                .iter()
                .flat_map(|b| &b.body)
                .filter_map(|&i| match &s.m.insts[i as usize].op {
                    Op::Call(f, args) if s.m.funcs[*f as usize].name == name => {
                        let index = if name.ends_with("Heap") { args[1] } else { args[2] };
                        (name.ends_with("Heap") || args[1] == bind)
                            .then(|| (index, s.m.int_value(args[3]) != Some(0)))
                    }
                    _ => None,
                })
                .collect()
        })
    }

    fn read(s: &mut Shader, h: V) {
        let (at, any, mask, align) = (s.m.i32(0), s.m.undef(s.t.i32), s.m.i8(1), s.m.i32(4));
        let r = s.op(s.entry, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[h, at, any, mask, align]);
        let x = s.m.extract(s.entry, r, 0);
        let (id, zero, col) = (s.m.i32(0), s.m.i32(0), s.m.i8(0));
        s.op(s.entry, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &[id, zero, col, x]);
    }

    #[test]
    fn a_raw_view_is_taken_from_the_table_at_the_same_number() {
        for apart in [false, true] {
            let mut s = Shader::new(false);
            let index = s.m.i32(1234);
            let h = s.heap_handle(s.entry, index, false, apart, (11, 0));
            read(&mut s, h);
            let index = s.m.i32(1234);
            assert_eq!(views(&mut s), [vec![], vec![(index, apart)]]);
        }
    }

    #[test]
    fn a_view_that_is_written_or_typed_stays_with_the_heap() {
        for props in [(11 | 0x1000, 0), (10, 0x409)] {
            let mut s = Shader::new(false);
            let index = s.m.i32(7);
            let h = s.heap_handle(s.entry, index, false, false, props);
            read(&mut s, h);
            let index = s.m.i32(7);
            assert_eq!(views(&mut s), [vec![(index, false)], vec![]]);
        }
    }

    fn in_two_branches(before: bool) -> Shader {
        let mut s = Shader::new(false);
        let constants = |s: &mut Shader, at, row| {
            let (one, row) = (s.m.i32(1), s.m.i32(row));
            let (space, kind) = (s.m.i32(3), s.m.i8(2));
            let bind = s.m.aggregate(s.t.bind, &[one, one, space, kind]);
            let no = s.m.bool(false);
            let h = s.op(at, "createHandleFromBinding", Attr::ReadNone, s.t.handle, 217, &[bind, one, no]);
            let (kind, size) = (s.m.i32(13), s.m.i32(65536));
            let props = s.m.aggregate(s.t.props, &[kind, size]);
            let h = s.op(at, "annotateHandle", Attr::ReadNone, s.t.handle, 216, &[h, props]);
            let r = s.op(at, "cbufferLoadLegacy.i32", Attr::ReadOnly, s.t.cbuf_ret, 59, &[h, row]);
            s.m.extract(at, r, 2)
        };
        let entry = s.entry;
        let zero = s.m.i32(0);
        let x = if before { constants(&mut s, entry, 0) } else { zero };
        let test = s.m.cmp(entry, pred::EQ, x, zero);
        let (a, b, end) = (s.m.new_block(), s.m.new_block(), s.m.new_block());
        s.m.terminate(entry, Term::CondBr(test, a, b));
        for at in [a, b] {
            let index = constants(&mut s, at, 5);
            let h = s.heap_handle(at, index, false, false, (11, 0));
            s.entry = at;
            read(&mut s, h);
            s.m.terminate(at, Term::Br(end));
        }
        s.entry = end;
        s
    }

    #[test]
    fn two_branches_take_a_view_once_where_the_constants_were_read_before_them() {
        for (before, takes) in [(true, 1), (false, 2)] {
            let mut s = in_two_branches(before);
            let [heap, table] = views(&mut s);
            assert_eq!((heap.len(), table.len()), (0, takes), "constants read before: {before}");
        }
    }
}
