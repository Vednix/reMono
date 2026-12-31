//! `LARP_FAST_FP` (`emit::fast_fp`, `bitcode::fastfp`): each lowering with the switch on,
//! and the translation with it off the same, byte for byte, as before the switch. A module
//! of its own, built only for tests (`crate::aux_sources`): it changes no kept
//! translation's key.

use super::{Lowered, Parts, lower};
use crate::emit::TEST_FAST_FP;
use crate::native::{ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource};
use crate::{io, ir, resource, structure};

const S_ENDPGM: u32 = 0xBF81_0000;
/// Operands: VGPR `n` is `256 + n`; inline constants 0, 0.5, 1.0, 2.0.
const V1: u16 = 257;
const V2: u16 = 258;
const V3: u16 = 259;
const K0: u16 = 128;
const KHALF: u16 = 240;
const K1: u16 = 242;
const K2: u16 = 244;

/// VOP1 `op vdst, src0`.
const fn vop1(op: u16, vdst: u8, src0: u16) -> u32 {
    0x7E00_0000 | (vdst as u32) << 17 | (op as u32) << 9 | (src0 as u32 & 0x1FF)
}

/// VOP2 `op vdst, src0, vsrc1` (`vsrc1` a VGPR number).
const fn vop2(op: u16, vdst: u8, src0: u16, vsrc1: u8) -> u32 {
    (op as u32) << 25 | (vdst as u32) << 17 | (vsrc1 as u32) << 9 | (src0 as u32 & 0x1FF)
}

/// VOP3 `op vdst, src0, src1, src2`.
const fn vop3(op: u16, vdst: u8, s0: u16, s1: u16, s2: u16) -> [u32; 2] {
    [0xD400_0000 | (op as u32) << 16 | vdst as u32, (s0 as u32 & 0x1FF) | (s1 as u32 & 0x1FF) << 9 | (s2 as u32 & 0x1FF) << 18]
}

/// VOPC `op vcc, src0, vsrc1`.
const fn vopc(op: u16, src0: u16, vsrc1: u8) -> u32 {
    0x7C00_0000 | (op as u32) << 17 | (vsrc1 as u32) << 9 | (src0 as u32 & 0x1FF)
}

const ADD: u16 = 0x003;
const SUB: u16 = 0x004;
const MUL_LEGACY: u16 = 0x007;
const MUL: u16 = 0x008;
const MIN: u16 = 0x00F;
const MAX: u16 = 0x010;
const FMAC: u16 = 0x02B;
const PKRTZ: u16 = 0x02F;
const CVT_F16: u16 = 0x00A;
const LOG: u16 = 0x027;
const RCP: u16 = 0x02A;
const SIN: u16 = 0x035;
const COS: u16 = 0x036;
const CMP_CLASS: u16 = 0x088;
const MAD: u16 = 0x141;
const FMA: u16 = 0x14B;
const MED3: u16 = 0x157;

/// The DXIL and the `dx.op`s of a compute program that loads its four root constants into
/// v1..v4, runs `body` and stores v1, with `LARP_FAST_FP` on (`fast`) or off.
fn lowered(body: &[u32], fast: bool) -> (Vec<u8>, Vec<String>) {
    let mut words = vec![
        0xBE85_0380, // s_mov_b32 s5, 0
        0xF408_0202, // s_load_dwordx4 s[8:11], s[4:5], 0
        0xFA00_0000,
        0x7E02_0200, // v_mov_b32 v1, s0
        0x7E04_0201, // v_mov_b32 v2, s1
        0x7E06_0202, // v_mov_b32 v3, s2
        0x7E08_0203, // v_mov_b32 v4, s3
    ];
    words.extend_from_slice(body);
    words.extend([0xE070_0000, 0x8002_0100, S_ENDPGM]); // buffer_store_dword v1, off, s[8:11], 0
    let row = |root, sgprs, user_data, slot| RootParam { root, table_offset_dwords: 0, sgprs, base_register: 0, user_data, slot };
    let native = NativeProgram {
        stage: HwStage::Cs,
        wave64: false,
        vgprs: 8,
        layout: vec![row(RootType::Constants, 4, 0, 0), row(RootType::Table, 1, 4, 1)],
        used: vec![UsedResource {
            kind: ResourceType::Uav,
            root: RootType::Table,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 0,
            dwords: 4,
            user_data: 4,
            slot: 1,
        }],
        io: StageIo::Cs(ComputeIo { rsrc2: 5 << 1, threads: [1, 1, 1] }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let p = ir::build(&native.code, false, native.vgprs).expect("ir::build");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
    let io = io::raise(&p, &native).expect("io::raise");
    let parts = Parts {
        native: &native,
        p: &p,
        st: &st,
        io: &io,
        res: &res,
        inputs: Vec::new(),
        outputs: Vec::new(),
        prims: Vec::new(),
        mesh_stride: 0,
    };
    // The default clean-up passes (the extra ones, on by default, off), so that off is the
    // translation as it was and on differs by this switch alone.
    let was = TEST_FAST_FP.replace(Some(fast));
    let was_passes = crate::emit::TEST_SHADER_OPT.replace(Some(crate::emit::bitcode::opt::DEFAULT));
    let (out, ops): (Lowered, _) = crate::emit::shader::recording(|| lower(&parts).expect("lower"));
    crate::emit::TEST_SHADER_OPT.set(was_passes);
    TEST_FAST_FP.set(was);
    (out.dxil, ops)
}

fn count(ops: &[String], name: &str) -> usize {
    ops.iter().filter(|o| *o == name).count()
}

/// The programs [`OFF_BEFORE`] was taken of: one of each lowering the switch changes, then
/// `RANDOM` random sequences of float operations.
fn programs() -> Vec<Vec<u32>> {
    let mut out: Vec<Vec<u32>> = vec![
        vec![vop2(ADD, 1, V1, 2)],
        vec![vop2(SUB, 1, V1, 2), vop2(MUL, 1, V1, 3)],
        vec![vop2(MAX, 1, V1, 2)],
        vec![vop2(MIN, 1, K1, 2)],
        vop3(MED3, 1, V1, K0, K1).to_vec(),
        vop3(MED3, 1, KHALF, V1, K2).to_vec(),
        vop3(MED3, 1, V1, V2, V3).to_vec(),
        vec![vop1(SIN, 1, V1)],
        vec![vop1(COS, 1, V1)],
        vec![vop1(CVT_F16, 1, V1)],
        vec![vop2(PKRTZ, 1, V1, 2)],
        vec![vop2(MUL_LEGACY, 1, V1, 2)],
        vec![vop1(RCP, 2, V2), vop2(MUL_LEGACY, 1, V1, 2)],
        vec![vop1(LOG, 2, V2), vop2(MUL_LEGACY, 1, V1, 2)],
        vec![vopc(CMP_CLASS, V1, 2), vop2(MUL_LEGACY, 1, V1, 2)],
        vop3(FMA, 1, V1, V2, V3).to_vec(),
        vec![vop2(FMAC, 1, V2, 3)],
        vop3(MAD, 1, V1, V2, V3).to_vec(),
    ];
    // xorshift64*, seeded: the same programs every run.
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = |n: u64| {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        state.wrapping_mul(0x2545_F491_4F6C_DD1D) % n
    };
    for _ in 0..RANDOM {
        let mut body = Vec::new();
        for _ in 0..1 + next(10) {
            let reg = |r: u64| (r % 4 + 1) as u8;
            let d = reg(next(4));
            let src = |r: u64| -> u16 { [V1, V2, V3, 260, K0, KHALF, K1, K2][r as usize] };
            let (a, b, c) = (src(next(8)), reg(next(4)), src(next(4)));
            match next(14) {
                0 => body.push(vop2(ADD, d, a, b)),
                1 => body.push(vop2(SUB, d, a, b)),
                2 => body.push(vop2(MUL, d, a, b)),
                3 => body.push(vop2(MUL_LEGACY, d, a, b)),
                4 => body.push(vop2(MIN, d, a, b)),
                5 => body.push(vop2(MAX, d, a, b)),
                6 => body.extend(vop3(MED3, d, a, 256 + u16::from(b), c)),
                7 => body.extend(vop3(FMA, d, a, 256 + u16::from(b), c)),
                8 => body.extend(vop3(MAD, d, a, 256 + u16::from(b), c)),
                9 => body.push(vop2(FMAC, d, a, b)),
                10 => body.push(vop1(RCP, d, a)),
                11 => body.push(vop1(if next(2) == 0 { SIN } else { COS }, d, a)),
                12 => body.push(vop1(CVT_F16, d, a)),
                _ => body.push(vop1(LOG, d, a)),
            }
        }
        out.push(body);
    }
    out
}

const RANDOM: usize = 64;

/// FNV-1a, 64 bits: a digest that stays the same from one Rust release to the next.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3))
}

/// [`programs`]' DXIL digests ([`fnv`], in decimal) as the translator gave them before the
/// switch was added: the switch off must give these. (A later change to the translator that
/// changes these programs on purpose takes its own digests here.)
const OFF_BEFORE: &[u64] = &[
    12261720168582677476, 3344061317562460188, 10535957103548762927, 8189533392200917492,
    8990871016693005039, 2366870056590184755, 12325298521320005295, 3106448014651147799,
    16691244287547132397, 7462714189845754041, 4397074400115113878, 8753100479134935044,
    17099479931639341978, 3437228336980025256, 2670761163441074034, 12939459839963069014,
    17663548879807882763, 5699423630842128037, 4197887483665100606, 17366011466285702368,
    5929502783717754112, 12433402951134062352, 8495780405115215097, 603928545496623066,
    4267824307967328546, 6099676771825816814, 13347425832204211275, 5378184042409217128,
    2773651404006008925, 2571172338932342169, 11420366809120752179, 6738844350119731054,
    18200492982424664252, 13965382853672226972, 16862129624278929359, 12797658555451200934,
    4496853305733388809, 16895245744648699038, 1819221606300760983, 6270518553999960314,
    2088872667860153007, 16737080863084049436, 10812525858005027778, 9120545750855495305,
    8977129653139197616, 3015219158102578890, 11670963539532064396, 2585073528159771772,
    3170062709733241142, 2683988810446604142, 14183866254701054112, 16554049688124791956,
    519809595577952234, 9851983103719681308, 4102360739876697899, 14095644302805053613,
    1834420613009558181, 1805372792073963565, 10531491373966285401, 373807588204061942,
    17979372647289715176, 11925635537045461804, 16897507236863156845, 16386547793870182533,
    17314560007613587297, 17054544778302086250, 11625063094875147818, 10705244742688323670,
    7443298178653566345, 7781721693958884050, 13688442230352696771, 9632986763344680649,
    5587077026475014199, 6266578515990112784, 9451500385895365706, 15596957523971962057,
    15273176989381534202, 2514533798380980515, 7245816223936348795, 4177598334001713063,
    15779431000627951487, 17185616765125022428,
];

#[test]
fn off_translates_as_before() {
    let digests: Vec<u64> = programs().iter().map(|b| fnv(&lowered(b, false).0)).collect();
    if std::env::var_os("FASTFP_TESTS_PRINT").is_some() {
        println!("{}", digests.iter().map(|d| format!("{d},")).collect::<Vec<_>>().join("\n"));
    }
    assert_eq!(digests, OFF_BEFORE);
}

#[test]
fn every_program_translates_with_it_on() {
    for body in programs() {
        let (off, _) = lowered(&body, false);
        let (on, _) = lowered(&body, true);
        assert!(!on.is_empty() && !off.is_empty());
    }
}

#[test]
fn plain_arithmetic_takes_the_fast_flags() {
    let body = [vop2(ADD, 1, V1, 2)];
    assert_ne!(lowered(&body, true).0, lowered(&body, false).0);
    // `v_mad_f32`'s multiply and add, unfused on the console: fast.
    let mad = vop3(MAD, 1, V1, V2, V3);
    assert_ne!(lowered(&mad, true).0, lowered(&mad, false).0);
}

#[test]
fn max_and_min_skip_the_two_zeros_test() {
    for body in [[vop2(MAX, 1, V1, 2)], [vop2(MIN, 1, V1, 2)]] {
        let (on, on_ops) = lowered(&body, true);
        let (off, off_ops) = lowered(&body, false);
        assert_eq!((count(&on_ops, "binary.f32"), count(&off_ops, "binary.f32")), (1, 1));
        assert!(on.len() < off.len(), "{body:x?}: {} vs {}", on.len(), off.len());
    }
}

#[test]
fn narrowing_to_16_bits_is_one_legacy_conversion() {
    let (_, on) = lowered(&[vop1(CVT_F16, 1, V1)], true);
    let (_, off) = lowered(&[vop1(CVT_F16, 1, V1)], false);
    assert_eq!((count(&on, "legacyF32ToF16"), count(&off, "legacyF32ToF16")), (1, 0));
    let (_, on) = lowered(&[vop2(PKRTZ, 1, V1, 2)], true);
    assert_eq!(count(&on, "legacyF32ToF16"), 2);
}

#[test]
fn med3_is_a_clamp_or_a_median_without_the_nan_test() {
    // med3(x, 0, 1): saturate.
    let (_, on) = lowered(&vop3(MED3, 1, V1, K0, K1), true);
    assert_eq!((count(&on, "unary.f32"), count(&on, "binary.f32")), (1, 0));
    // med3(0.5, x, 2): max then min.
    let (_, on) = lowered(&vop3(MED3, 1, KHALF, V1, K2), true);
    assert_eq!((count(&on, "unary.f32"), count(&on, "binary.f32")), (0, 2));
    // Three variables: min, max, min, max; the exact form takes a fifth for NaN.
    let (on, on_ops) = lowered(&vop3(MED3, 1, V1, V2, V3), true);
    let (off, off_ops) = lowered(&vop3(MED3, 1, V1, V2, V3), false);
    assert_eq!((count(&on_ops, "binary.f32"), count(&off_ops, "binary.f32")), (4, 5));
    assert!(on.len() < off.len());
}

#[test]
fn sine_and_cosine_skip_the_exact_tests() {
    for op in [SIN, COS] {
        let (_, on) = lowered(&[vop1(op, 1, V1)], true);
        let (_, off) = lowered(&[vop1(op, 1, V1)], false);
        // round_ne and the function; the exact form takes `fabs` for the half/quarter turn.
        assert_eq!((count(&on, "unary.f32"), count(&off, "unary.f32")), (2, 3));
    }
}

#[test]
fn legacy_multiply_is_a_plain_product_unless_guarded() {
    let plain = |legacy: &[u32], mul: &[u32]| lowered(legacy, true).0 == lowered(mul, true).0;
    assert!(plain(&[vop2(MUL_LEGACY, 1, V1, 2)], &[vop2(MUL, 1, V1, 2)]));
    // A reciprocal or a logarithm as a factor may be an infinity: the legacy rule stays
    // (0 times an infinity is 0 there).
    for first in [vop1(RCP, 2, V2), vop1(LOG, 2, V2)] {
        assert!(!plain(&[first, vop2(MUL_LEGACY, 1, V1, 2)], &[first, vop2(MUL, 1, V1, 2)]));
    }
    // So where the program tests the product's class.
    let class = vopc(CMP_CLASS, V1, 2);
    assert!(!plain(&[vop2(MUL_LEGACY, 1, V1, 2), class], &[vop2(MUL, 1, V1, 2), class]));
}

/// Every program, with the switch on, is DXIL the validator takes (where `dxil.dll` is
/// found: `LARP_DXIL`, or the Windows SDK's).
#[test]
fn the_validator_takes_the_fast_flags() {
    let Ok(mut v) = crate::emit::validator::Validator::load(crate::emit::validator::Validator::default_path().as_deref()) else {
        eprintln!("no dxil.dll: not validated");
        return;
    };
    for body in programs() {
        let (mut on, _) = lowered(&body, true);
        v.validate(&mut on).unwrap_or_else(|e| panic!("{body:x?}: DXIL validation failed: {e}"));
    }
}
