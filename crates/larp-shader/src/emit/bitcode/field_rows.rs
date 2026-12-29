//! Coalescing raw buffer field loads into 16-byte / 8-byte aligned vector loads on NVIDIA.
//!
//! NVIDIA GPUs split `rawBufferLoad` with `align=4` into scalar 32-bit loads,
//! whereas `align=16, mask=15` issues a single 128-bit load. After
//! [`Module::roomy_addresses`] leaves each load's address as `base + field`:
//! - [`Module::join_field_rows`] merges fields whose `base` is provably 16-byte
//!   or 8-byte aligned into one aligned vector load per row (within a block or
//!   across dominated blocks when `across` is true).
//! - [`Module::turn_field_rows`] handles arbitrary-alignment elements (such as
//!   100-byte stride records) by reading enclosing 16-byte memory rows and
//!   selecting each dword according to `base & 12`.

use std::collections::BTreeSet;

use super::opt::Tree;
use super::{Bin, FxHashMap, Inst, Module, Op, TypeDef, V, pred};

const FIELD: u64 = 0x1000;
const DEPTH: u32 = 6;
/// `2 * CONSTANTS_REACH`: adding a field `< 0x1000` to any address `<= SAFE_BASE`
/// cannot wrap 32-bit unsigned arithmetic.
const SAFE_BASE: u64 = 2 * crate::emit::shader::CONSTANTS_REACH;

struct Row {
    block: usize,
    at: usize,
    load: u32,
    state: usize,
    dwords: u8,
    of: Vec<(u32, i32)>,
}

fn shape(dwords: u8) -> (u32, u32, u32) {
    let (first, last) = (dwords.trailing_zeros(), 7 - dwords.leading_zeros());
    match (first, last) {
        (a, b) if a == b => (a, 1, 4),
        (0, 1) | (2, 3) => (first, 3, 8),
        _ => (0, 15, 16),
    }
}

struct Turned {
    block: usize,
    at: usize,
    load: u32,
    state: usize,
    base: V,
    dwords: BTreeSet<u32>,
    of: Vec<(u32, u32)>,
}

fn rows_of(k: u32) -> std::ops::RangeInclusive<u32> {
    k / 4..=(k + 3) / 4
}

impl Turned {
    fn trim(&mut self) -> bool {
        loop {
            let mut asked: FxHashMap<u32, u32> = Default::default();
            for r in self.dwords.iter().flat_map(|&k| rows_of(k)) {
                *asked.entry(r).or_default() += 1;
            }
            let Some(&k) = self.dwords.iter().find(|&&k| rows_of(k).any(|r| asked[&r] == 1)) else {
                break;
            };
            self.dwords.remove(&k);
        }
        let mut together: Vec<(Vec<u32>, u32, u32)> = Vec::new();
        for &k in &self.dwords {
            let (from, to) = rows_of(k).into_inner();
            match together.last_mut() {
                Some((dwords, _, last)) if from <= *last => {
                    dwords.push(k);
                    *last = to;
                }
                _ => together.push((vec![k], from, to)),
            }
        }
        self.dwords = together
            .into_iter()
            .filter(|(d, from, to)| d.len() as u32 >= to - from + 3)
            .flat_map(|(d, ..)| d)
            .collect();
        !self.dwords.is_empty()
    }
}

impl Module {
    fn is_heap_view(&self, handle: V) -> bool {
        self.call_args(handle, "dx.op.annotateHandle")
            .and_then(|a| a.get(1).copied())
            .is_some_and(|h| self.call_args(h, "dx.op.createHandleFromHeap").is_some())
    }

    /// Guaranteed number of trailing zero bits of an i32 value.
    fn even_low_bits(&self, v: V, depth: u32) -> u32 {
        if let Some((_, k)) = self.int_k(v) {
            return (k as u32).trailing_zeros();
        }
        let Some(next) = depth.checked_sub(1) else {
            return 0;
        };
        let both = |a, b| self.even_low_bits(a, next).min(self.even_low_bits(b, next));
        match self.op_of(v) {
            Some(&Op::Bin(Bin::Add | Bin::Sub | Bin::Or | Bin::Xor, a, b)) | Some(&Op::Select(_, a, b)) => {
                both(a, b)
            }
            Some(&Op::Bin(Bin::And, a, b)) => self.even_low_bits(a, next).max(self.even_low_bits(b, next)),
            Some(&Op::Bin(Bin::Shl, a, s)) => {
                if let Some((_, sh)) = self.int_k(s) {
                    (self.even_low_bits(a, next) + (sh as u32)).min(32)
                } else {
                    0
                }
            }
            Some(&Op::Bin(Bin::Mul, a, b)) => {
                (self.even_low_bits(a, next) + self.even_low_bits(b, next)).min(32)
            }
            Some(Op::Phi(from)) => from
                .iter()
                .map(|&(x, _)| if x == v { 32 } else { self.even_low_bits(x, next) })
                .min()
                .unwrap_or(0),
            Some(op) => match self.binary_i32_args_of(op, 40).or_else(|| self.binary_i32_args_of(op, 39)) {
                Some((a, b)) => both(a, b),
                None => 0,
            },
            None => 0,
        }
    }

    fn start_low_bits(&self, v: V, depth: u32) -> u32 {
        self.even_low_bits(v, depth)
    }

    pub(crate) fn join_field_rows(&mut self, across: bool) -> bool {
        let tree = self.dominator_tree();
        let rows = self.field_rows(&tree, across);
        if rows.is_empty() {
            return false;
        }
        let int = self.int(32);
        let mut now: FxHashMap<(u32, u32), (u32, u32)> = Default::default();
        let mut before: Vec<(usize, usize, u32)> = Vec::new();
        for (base, start, row) in &rows {
            let (first, mask, align) = shape(row.dwords);
            let mut address = *base;
            if start + 4 * first != 0 {
                let field = self.i32(start + 4 * first);
                let id = self.insts.len() as u32;
                self.insts.push(Inst { ty: int, op: Op::Bin(Bin::Add, address, field) });
                before.push((row.block, row.at, id));
                address = V::Inst(id);
            }
            let mask = self.i8(mask as u8);
            let align = self.i32(align);
            let Inst { ty, op: Op::Call(f, args) } = &self.insts[row.load as usize] else {
                unreachable!()
            };
            let args = vec![args[0], args[1], address, args[3], mask, align];
            let load = Inst { ty: *ty, op: Op::Call(*f, args) };
            let id = self.insts.len() as u32;
            self.insts.push(load);
            before.push((row.block, row.at, id));
            for &(load, offset) in &row.of {
                for lane in 0..4 {
                    let dword = offset + lane as i32;
                    if (0..4).contains(&dword) && row.dwords & (1 << dword) != 0 {
                        now.insert((load, lane), (id, dword as u32 - first));
                    }
                }
            }
        }
        for inst in &mut self.insts {
            if let Op::Extract(V::Inst(load), lane) = inst.op
                && let Some(&(load, lane)) = now.get(&(load, lane))
            {
                inst.op = Op::Extract(V::Inst(load), lane);
            }
        }
        self.put_before(before);
        self.drop_dead();
        true
    }

    fn element_and_field(&self, v: V) -> (V, u64) {
        if let Some(&Op::Bin(Bin::Add, a, b)) = self.op_of(v) {
            for (base, k) in [(a, b), (b, a)] {
                if let Some((32, k)) = self.int_k(k)
                    && k < FIELD
                    && self.int_k(base).is_none()
                    && self.unsigned_max(base, 32, DEPTH) <= SAFE_BASE
                {
                    return (base, k);
                }
            }
        }
        (v, 0)
    }

    fn changes_buffers(&self, i: u32) -> bool {
        let Op::Call(f, _) = &self.insts[i as usize].op else {
            return false;
        };
        let name = self.funcs[*f as usize].name.as_str();
        let name = name.strip_prefix("dx.op.").unwrap_or(name);
        let views = |mode: u32| mode & 6 != 0;
        ["bufferStore", "rawBufferStore", "atomic"].iter().any(|n| name.starts_with(n))
            || (name.starts_with("barrier") && self.barrier_mode(i).is_none_or(views))
    }

    fn has_any_buffer_stores(&self) -> bool {
        self.blocks
            .iter()
            .flat_map(|b| &b.body)
            .any(|&i| self.changes_buffers(i))
    }

    fn lanes_read(&self) -> Vec<u8> {
        let mut lanes = vec![0u8; self.insts.len()];
        for block in &self.blocks {
            for &i in block.phis.iter().chain(&block.body) {
                let op = &self.insts[i as usize].op;
                if let &Op::Extract(V::Inst(x), lane @ 0..=3) = op {
                    lanes[x as usize] |= 1 << lane;
                    continue;
                }
                super::for_each_operand(op, |v| {
                    if let V::Inst(i) = v {
                        lanes[i as usize] |= 1 << 7;
                    }
                });
            }
        }
        lanes
    }

    fn field_load(&self, i: u32) -> Option<(u32, V, V, u32)> {
        let (func, args, _) = self.raw_srv_load(i)?;
        let &[_, handle, address, element, _, align] = args else {
            return None;
        };
        if !self.is_undef(element)
            || self.int_k(align) != Some((32, 4))
            || self.int_k(address).is_some()
            || !self.is_heap_view(handle)
        {
            return None;
        }
        let (base, start) = self.element_and_field(address);
        start.is_multiple_of(4).then_some((func, handle, base, start as u32))
    }

    pub(crate) fn turn_field_rows(&mut self) -> bool {
        let tree = self.dominator_tree();
        let lanes = self.lanes_read();
        let states = self
            .has_any_buffer_stores()
            .then(|| self.memory_regions_by(&tree, |i| self.changes_buffers(i)));
        let mut all: Vec<Turned> = Vec::new();
        for &b in &tree.order {
            let mut state = states.as_ref().map_or(0, |s| s[b]);
            let mut here: FxHashMap<(u32, V, V), usize> = Default::default();
            for (at, &i) in self.blocks[b].body.iter().enumerate() {
                if states.is_some() && self.changes_buffers(i) {
                    state = self.blocks.len() + i as usize;
                }
                let read = lanes[i as usize];
                if read == 0 || read >> 7 != 0 {
                    continue;
                }
                let Some((func, handle, base, start)) = self.field_load(i) else {
                    continue;
                };
                // Only safe to turn if `base + 16 * max_row` cannot wrap 32-bit unsigned.
                if self.unsigned_max(base, 32, DEPTH) > SAFE_BASE {
                    continue;
                }
                let group = here.entry((func, handle, base)).or_insert(usize::MAX);
                if all.get(*group).is_none_or(|t| t.state != state) {
                    *group = all.len();
                    all.push(Turned {
                        block: b,
                        at,
                        load: i,
                        state,
                        base,
                        dwords: BTreeSet::new(),
                        of: Vec::new(),
                    });
                }
                let t = &mut all[*group];
                t.dwords.extend((0..4).filter(|l| read & (1 << l) != 0).map(|l| start / 4 + l));
                t.of.push((i, start / 4));
            }
        }
        all.retain_mut(Turned::trim);
        if all.is_empty() {
            return false;
        }
        let (int, bit) = (self.int(32), self.int(1));
        let mut now: FxHashMap<(u32, u32), Op> = Default::default();
        let mut before: Vec<(usize, usize, u32)> = Vec::new();
        for t in &all {
            let [zero, four, eight, down] = [0, 4, 8, !15u32].map(|n| self.i32(n));
            let mut put = |m: &mut Module, ty, op| {
                let id = m.insts.len() as u32;
                m.insts.push(Inst { ty, op });
                before.push((t.block, t.at, id));
                V::Inst(id)
            };
            let start = put(self, int, Op::Bin(Bin::And, t.base, down));
            let [one, two] = [four, eight].map(|size| {
                let part = put(self, int, Op::Bin(Bin::And, t.base, size));
                put(self, bit, Op::Cmp(pred::NE, part, zero))
            });
            let Inst { ty, op: Op::Call(f, args) } = &self.insts[t.load as usize] else {
                unreachable!()
            };
            let (ty, f, args) = (*ty, *f, args.clone());
            let TypeDef::Struct(_, lane_tys) = &self.types[ty.0 as usize] else {
                unreachable!()
            };
            let lane_ty = lane_tys[0];
            let rows: BTreeSet<u32> = t.dwords.iter().flat_map(|&k| rows_of(k)).collect();
            let (all_four, sixteen) = (self.i8(15), self.i32(16));
            let mut word: FxHashMap<u32, V> = Default::default();
            for &r in &rows {
                let mut address = start;
                if r != 0 {
                    let by = self.i32(16 * r);
                    address = put(self, int, Op::Bin(Bin::Add, start, by));
                }
                let load = put(
                    self,
                    ty,
                    Op::Call(f, vec![args[0], args[1], address, args[3], all_four, sixteen]),
                );
                for lane in 0..4 {
                    word.insert(4 * r + lane, put(self, lane_ty, Op::Extract(load, lane)));
                }
            }
            let mut near: FxHashMap<u32, V> = Default::default();
            for &d in &t.dwords {
                let [low, high] = [d, d + 2].map(|d| {
                    if let Some(&v) = near.get(&d) {
                        return v;
                    }
                    let v = put(self, lane_ty, Op::Select(one, word[&(d + 1)], word[&d]));
                    near.insert(d, v);
                    v
                });
                for &(load, first) in &t.of {
                    if (first..first + 4).contains(&d) {
                        now.insert((load, d - first), Op::Select(two, high, low));
                    }
                }
            }
        }
        for inst in &mut self.insts {
            if let Op::Extract(V::Inst(load), lane) = inst.op
                && let Some(op) = now.get(&(load, lane))
            {
                inst.op = op.clone();
            }
        }
        self.put_before(before);
        self.drop_dead();
        true
    }

    fn put_before(&mut self, mut new: Vec<(usize, usize, u32)>) {
        new.sort_unstable_by_key(|&(b, at, id)| std::cmp::Reverse((b, at, id)));
        for (b, at, id) in new {
            self.blocks[b].body.insert(at, id);
        }
    }

    fn field_rows(&self, tree: &Tree, across: bool) -> Vec<(V, u32, Row)> {
        let lanes = self.lanes_read();
        let states = self
            .has_any_buffer_stores()
            .then(|| self.memory_regions_by(tree, |i| self.changes_buffers(i)));
        let mut order = Vec::new();
        let mut elements: FxHashMap<(u32, V, V, u32), Vec<Row>> = Default::default();
        let mut low_cache: FxHashMap<V, u32> = Default::default();
        for &b in &tree.order {
            let mut state = states.as_ref().map_or(0, |s| s[b]);
            for (at, &i) in self.blocks[b].body.iter().enumerate() {
                if states.is_some() && self.changes_buffers(i) {
                    state = self.blocks.len() + i as usize;
                }
                let read = lanes[i as usize];
                if read == 0 || read >> 7 != 0 {
                    continue;
                }
                let Some((func, handle, base, start)) = self.field_load(i) else {
                    continue;
                };
                if self.unsigned_max(base, 32, DEPTH) > SAFE_BASE {
                    continue;
                }
                let low = *low_cache.entry(base).or_insert_with(|| self.start_low_bits(base, DEPTH));
                if low < 3 {
                    continue;
                }
                let size = if low == 3 { 8 } else { 16 };
                let (from, to) = (
                    start + 4 * read.trailing_zeros(),
                    start + 4 * (7 - read.leading_zeros()),
                );
                for row in from / size..=to / size {
                    let row = row * size;
                    let offset = (start as i32 - row as i32) / 4;
                    let dwords = (0..4)
                        .filter(|l| read & (1 << l) != 0)
                        .map(|l| offset + l)
                        .filter(|d| (0..size as i32 / 4).contains(d))
                        .fold(0, |m, d| m | (1u8 << d));
                    if dwords == 0 {
                        continue;
                    }
                    let key = (func, handle, base, row);
                    let rows = elements.entry(key).or_insert_with(|| {
                        order.push(key);
                        Vec::new()
                    });
                    match rows
                        .iter_mut()
                        .find(|r| r.state == state && (r.block == b || (across && tree.dominates(r.block, b))))
                    {
                        Some(r) => {
                            r.dwords |= dwords;
                            r.of.push((i, offset));
                        }
                        None => rows.push(Row { block: b, at, load: i, state, dwords, of: vec![(i, offset)] }),
                    }
                }
            }
        }
        let one = |r: &Row| r.of.len() == 1 && r.dwords.is_power_of_two() && lanes[r.load as usize].is_power_of_two();
        order
            .iter()
            .flat_map(|k| elements.remove(k).unwrap_or_default().into_iter().map(|r| (k.2, k.3, r)))
            .filter(|(.., r)| !one(r))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Attr, Cast, Term};
    use super::*;
    use crate::emit::shader::Shader;

    fn word(s: &mut Shader, row: u32) -> V {
        let (b, h, r) = (s.entry, s.root_cbv_handle(0), s.m.i32(row));
        let load = s.op(b, "cbufferLoadLegacy.i32", Attr::ReadOnly, s.t.cbuf_ret, 59, &[h, r]);
        s.m.extract(b, load, 0)
    }

    fn element_of(s: &mut Shader, stride: u32) -> (V, V) {
        let b = s.entry;
        let (slot, index) = (word(s, 0), word(s, 1));
        let stride = s.m.i32(stride);
        let base = s.m.bin(b, Bin::Mul, index, stride);
        let no = s.m.bool(false);
        let h = s.op(b, "createHandleFromHeap", Attr::ReadNone, s.t.handle, 218, &[slot, no, no]);
        (s.annotate(b, h, 11, 0), base)
    }

    fn element(s: &mut Shader) -> (V, V) {
        element_of(s, 48)
    }

    fn load(s: &mut Shader, b: usize, (handle, base): (V, V), field: u32, width: u32) {
        let k = s.m.i32(field);
        let at = if field == 0 { base } else { s.m.bin(b, Bin::Add, base, k) };
        let ret = s.m.named_struct("dx.types.ResRet.i32", vec![s.t.i32; 5]);
        let (none, mask, four) = (s.m.undef(s.t.i32), s.m.i8(((1 << width) - 1) as u8), s.m.i32(4));
        let l = s.op(b, "rawBufferLoad.i32", Attr::ReadOnly, ret, 139, &[handle, at, none, mask, four]);
        for lane in 0..width {
            let word = s.m.extract(b, l, lane);
            let v = s.m.cast(b, Cast::Bitcast, word, s.t.f32);
            let (zero, col) = (s.m.i32(0), s.m.i8(0));
            s.op(b, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &[zero, zero, col, v]);
        }
    }

    fn seen(s: &Shader) -> (Vec<(u64, u32)>, Vec<u64>) {
        let (mut loads, mut shown) = (Vec::new(), Vec::new());
        for &i in s.m.blocks.iter().flat_map(|b| &b.body) {
            if let Some((_, args, _)) = s.m.raw_srv_load(i) {
                let mask = s.m.int_k(args[4]).expect("mask").1;
                loads.push((s.m.element_and_field(args[2]).1, mask.count_ones()));
            }
            if let Some(args) = s.m.call_args(V::Inst(i), "dx.op.storeOutput.f32") {
                let Some(&Op::Cast(_, word)) = s.m.op_of(args[4]) else { panic!("cast") };
                let Some(&Op::Extract(V::Inst(l), lane)) = s.m.op_of(word) else { panic!("lane") };
                let (_, args, _) = s.m.raw_srv_load(l).expect("load");
                shown.push(s.m.element_and_field(args[2]).1 + 4 * u64::from(lane));
            }
        }
        (loads, shown)
    }

    #[test]
    fn fields_of_one_row_come_with_one_load_and_keep_their_values() {
        let mut s = Shader::new(false);
        let e = element(&mut s);
        let b = s.entry;
        for (field, width) in [(48, 1), (0, 1), (52, 1), (12, 1), (40, 2), (60, 1), (16, 1)] {
            load(&mut s, b, e, field, width);
        }
        s.m.terminate(b, Term::Ret);
        assert!(s.m.roomy_addresses());
        let before = seen(&s).1;
        assert!(s.m.join_field_rows(false));
        let (loads, shown) = seen(&s);
        assert_eq!(shown, before);
        assert_eq!(loads, [(48, 4), (0, 4), (40, 2), (16, 1)]);
    }

    #[test]
    fn a_load_on_one_way_only_is_not_taken_in_by_another_way() {
        let mut s = Shader::new(false);
        let e = element(&mut s);
        let entry = s.entry;
        let (left, right, end) = (s.m.new_block(), s.m.new_block(), s.m.new_block());
        load(&mut s, entry, e, 16, 1);
        load(&mut s, left, e, 4, 1);
        load(&mut s, left, e, 8, 1);
        load(&mut s, right, e, 12, 1);
        load(&mut s, end, e, 0, 1);
        load(&mut s, end, e, 24, 1);
        let way = word(&mut s, 2);
        let zero = s.m.i32(0);
        let way = s.m.cmp(entry, pred::SLT, way, zero);
        s.m.terminate(entry, Term::CondBr(way, left, right));
        s.m.terminate(left, Term::Br(end));
        s.m.terminate(right, Term::Br(end));
        s.m.terminate(end, Term::Ret);
        assert!(s.m.roomy_addresses());
        let mut near = seen(&s).1;
        assert!(s.m.join_field_rows(false));
        let (loads, mut shown) = seen(&s);
        near.sort_unstable();
        shown.sort_unstable();
        assert_eq!(shown, near);
        assert_eq!(loads.len(), 5);
        assert!(s.m.join_field_rows(true));
        let (loads, mut shown) = seen(&s);
        shown.sort_unstable();
        assert_eq!(shown, near);
        assert_eq!(loads, [(16, 4), (0, 4), (12, 1), (0, 1)]);
    }

    #[test]
    fn a_row_names_the_alignment_its_elements_have() {
        for (stride, rows) in [
            (48, vec![(0, 4, 16), (24, 2, 8)]),
            (24, vec![(0, 2, 8), (8, 2, 8), (24, 2, 8)]),
            (20, vec![]),
        ] {
            let mut s = Shader::new(false);
            let e = element_of(&mut s, stride);
            let b = s.entry;
            for (field, width) in [(0, 4), (24, 2)] {
                load(&mut s, b, e, field, width);
            }
            s.m.terminate(b, Term::Ret);
            assert!(s.m.roomy_addresses());
            let before = seen(&s).1;
            assert_eq!(s.m.join_field_rows(false), !rows.is_empty(), "stride {stride}");
            if rows.is_empty() {
                continue;
            }
            assert_eq!(seen(&s).1, before);
            let aligned = |&i: &u32| {
                let (_, args, _) = s.m.raw_srv_load(i)?;
                let k = |v| s.m.int_k(v).expect("const").1;
                Some((s.m.element_and_field(args[2]).1, k(args[4]).count_ones(), k(args[5])))
            };
            assert_eq!(s.m.blocks[b].body.iter().filter_map(aligned).collect::<Vec<_>>(), rows);
        }
    }

    fn value(s: &Shader, v: V, (base, at): (V, u32)) -> u32 {
        let of = |v| value(s, v, (base, at));
        if v == base {
            return at;
        }
        if let Some((_, k)) = s.m.int_k(v) {
            return k as u32;
        }
        match s.m.op_of(v).expect("inst") {
            &Op::Bin(Bin::Add, a, b) => of(a) + of(b),
            &Op::Bin(Bin::And, a, b) => of(a) & of(b),
            &Op::Cmp(pred::NE, a, b) => u32::from(of(a) != of(b)),
            &Op::Select(c, a, b) => of(if of(c) != 0 { a } else { b }),
            &Op::Cast(_, x) => of(x),
            &Op::Extract(V::Inst(l), lane) => {
                let (_, args, _) = s.m.raw_srv_load(l).expect("load");
                let (from, mask, align) = (of(args[2]), of(args[4]), of(args[5]));
                assert!(from.is_multiple_of(align) && mask & (1 << lane) != 0);
                from / 4 + lane
            }
            op => panic!("{op:?}"),
        }
    }

    #[test]
    fn an_element_that_begins_anywhere_is_read_by_rows_of_memory() {
        let mut s = Shader::new(false);
        let e = element_of(&mut s, 100);
        let b = s.entry;
        let fields = [(4, 4), (28, 1), (20, 2), (32, 3), (72, 1), (88, 2)];
        for (field, width) in fields {
            load(&mut s, b, e, field, width);
        }
        s.m.terminate(b, Term::Ret);
        assert!(s.m.roomy_addresses());
        assert!(!s.m.join_field_rows(true));
        let shown = |s: &Shader| -> Vec<V> {
            s.m.blocks[b]
                .body
                .iter()
                .filter_map(|&i| Some(s.m.call_args(V::Inst(i), "dx.op.storeOutput.f32")?[4]))
                .collect()
        };
        let loads = |s: &Shader| {
            s.m.blocks[b]
                .body
                .iter()
                .filter(|&&i| s.m.raw_srv_load(i).is_some())
                .count()
        };
        let first = *s.m.blocks[b]
            .body
            .iter()
            .find(|&&i| s.m.raw_srv_load(i).is_some())
            .expect("load");
        let base = s.m.field_load(first).expect("field").2;
        assert!(s.m.turn_field_rows());
        assert_eq!(loads(&s), 4 + 2);
        let asked: Vec<u32> = fields
            .iter()
            .flat_map(|&(field, width)| (0..width).map(move |l| field / 4 + l))
            .collect();
        for at in [1600, 1604, 1608, 1612] {
            let got: Vec<u32> = shown(&s).iter().map(|&v| value(&s, v, (base, at))).collect();
            assert_eq!(got, asked.iter().map(|k| at / 4 + k).collect::<Vec<_>>(), "from {at}");
        }
        assert!(!s.m.turn_field_rows());
    }

    #[test]
    fn a_store_between_two_loads_keeps_them_apart() {
        let mut s = Shader::new(false);
        let e = element(&mut s);
        let b = s.entry;
        load(&mut s, b, e, 0, 1);
        load(&mut s, b, e, 4, 1);
        let (h, at, none) = (s.annotate(b, e.0, 11 | 0x1000, 0), s.m.i32(0), s.m.undef(s.t.i32));
        let (value, one, four) = (s.m.i32(7), s.m.i8(1), s.m.i32(4));
        s.op(
            b,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            s.t.void,
            140,
            &[h, at, none, value, none, none, none, one, four],
        );
        load(&mut s, b, e, 8, 1);
        load(&mut s, b, e, 12, 1);
        s.m.terminate(b, Term::Ret);
        assert!(s.m.roomy_addresses());
        assert!(s.m.join_field_rows(true));
        assert_eq!(seen(&s).0, [(0, 2), (8, 2)]);
    }
}
