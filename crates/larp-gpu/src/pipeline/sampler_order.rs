//! Cross-process static sampler numbering proof for cached NVIDIA pipelines.
//!
//! NVIDIA's Windows D3D12 driver assigns static sampler table indices on a
//! first-come-first-served basis per process, and compiled pipeline blobs bake
//! those indices in. If a third-party overlay or layer allocates static
//! samplers before ours, loading blobs from an earlier process samples through
//! the wrong samplers without error (e.g., wrap vs clamp on bloom).
//!
//! Each distinct numbering stores a tiny proof file (`sampler-order-<n>.bin`)
//! beside the pipeline blobs containing probe pipelines that sample a 2-texel
//! texture through every title static sampler and record the exact bit patterns.
//! On startup we run the proof once; whichever proof reproduces its recorded
//! answers identifies this process's numbering (`Order::Proven`), and its 8-byte
//! ID is folded into every sampler-bearing blob name and the warm manifest.

use std::cell::Cell;
use std::io;
use std::mem::ManuallyDrop;
use std::path::Path;
use std::sync::OnceLock;

use super::samplers::TITLE;
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32_FLOAT, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, s};

/// Maximum distinct process sampler numberings stored beside the blobs.
const KEPT: usize = 8;
const MAGIC: &[u8; 8] = b"RMNSMP01";
/// Two probes covering all 27 title samplers (FXC cs_5_1 allows 16 sampler registers).
const PARTS: [std::ops::Range<usize>; 2] = [0..14, 14..TITLE.len()];
/// Coordinates outside `[0, 1]` that distinguish clamp, wrap, mirror, and border modes.
const READS: [&str; 3] = ["1.375", "-0.2", "2.3"];
const OUT: u64 = 256;
const WAIT_MS: u32 = 5000;

/// Sampler-numbering identity for cached pipeline blobs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Order {
    /// Matches a verified proof on disk; blobs are keyed by this 8-byte ID.
    Proven([u8; 8]),
    /// All proof slots belong to other numberings; blobs stay process-local.
    OwnRun,
    /// No cache directory configured or GPU probe failed; keep existing naming.
    Unknown,
}

/// Resolves this process's static sampler numbering once against the blob directory.
pub(super) fn order(device: &ID3D12Device) -> Order {
    static ORDER: OnceLock<Order> = OnceLock::new();
    *ORDER.get_or_init(|| {
        let Some(scope) = super::blobs::entries_dir() else {
            return Order::Unknown;
        };
        let began = std::time::Instant::now();
        match Bench::new(device).and_then(|bench| find(scope, &bench)) {
            Ok((order, place)) => {
                tracing::info!(
                    ?order,
                    place,
                    ms = began.elapsed().as_secs_f64() * 1e3,
                    "static samplers: verified process sampler numbering against pipeline cache"
                );
                order
            }
            Err(error) => {
                tracing::warn!(%error, "static samplers: could not verify process sampler numbering");
                Order::Unknown
            }
        }
    })
}

trait Prover {
    fn prove(&self) -> Result<Proof, String>;
    /// `Some(true)` if the proof matches this process, `Some(false)` if another numbering,
    /// `None` if the driver rejected the cached probe blob.
    fn holds(&self, proof: &Proof) -> Result<Option<bool>, String>;
}

fn find(dir: &Path, prover: &impl Prover) -> Result<(Order, usize), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for place in 0..KEPT {
        let path = dir.join(format!("sampler-order-{place}.bin"));
        for _ in 0..3 {
            match std::fs::read(&path) {
                Ok(bytes) => {
                    if let Some(proof) = Proof::parse(&bytes) {
                        match prover.holds(&proof)? {
                            Some(true) => return Ok((Order::Proven(proof.id()), place)),
                            Some(false) => break,
                            None => {}
                        }
                    }
                    let _ = std::fs::remove_file(&path);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
            let proof = prover.prove()?;
            if keep(&path, &proof.bytes()).map_err(|e| e.to_string())? {
                return Ok((Order::Proven(proof.id()), place));
            }
        }
    }
    Ok((Order::OwnRun, KEPT))
}

fn keep(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    let own = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&own, bytes)?;
    let kept = match std::fs::hard_link(&own, path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(_) => return std::fs::rename(&own, path).map(|()| true),
    };
    let _ = std::fs::remove_file(&own);
    kept
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    answers: Vec<u32>,
    blob: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Proof {
    salt: u32,
    parts: Vec<Part>,
}

impl Proof {
    fn bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend(self.salt.to_le_bytes());
        out.extend((self.parts.len() as u32).to_le_bytes());
        for part in &self.parts {
            out.extend((part.answers.len() as u32).to_le_bytes());
            out.extend(part.answers.iter().flat_map(|a| a.to_le_bytes()));
            out.extend((part.blob.len() as u32).to_le_bytes());
            out.extend(&part.blob);
        }
        let hash = *blake3::hash(&out).as_bytes();
        out.extend(hash);
        out
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let (body, hash) = bytes.split_at_checked(bytes.len().checked_sub(32)?)?;
        if blake3::hash(body).as_bytes() != hash {
            return None;
        }
        let mut rest = body.strip_prefix(MAGIC)?;
        let mut take = |n: usize| {
            let (now, after) = rest.split_at_checked(n)?;
            rest = after;
            Some(now)
        };
        let word = |b: &[u8]| u32::from_le_bytes(b.try_into().expect("four bytes"));
        let salt = word(take(4)?);
        let parts = (0..word(take(4)?))
            .map(|_| {
                let answers = word(take(4)?) as usize;
                let answers = take(answers.checked_mul(4)?)?.chunks_exact(4).map(word).collect();
                let blob = word(take(4)?) as usize;
                Some(Part { answers, blob: take(blob)?.to_vec() })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Proof { salt, parts })
    }

    fn id(&self) -> [u8; 8] {
        blake3::hash(&self.bytes()).as_bytes()[..8].try_into().expect("eight bytes")
    }
}

fn compares(n: usize) -> bool {
    (TITLE[n][0] & 0x80) != 0
}

fn source(part: std::ops::Range<usize>, salt: u32) -> String {
    use std::fmt::Write;
    let mut text = String::from("Texture2D<float> t : register(t0);\nRWByteAddressBuffer o : register(u0);\n");
    for (register, n) in part.clone().enumerate() {
        let kind = if compares(n) { "SamplerComparisonState" } else { "SamplerState" };
        let _ = writeln!(text, "{kind} s{register} : register(s{register});");
    }
    let _ = writeln!(text, "[numthreads(1, 1, 1)]\nvoid main() {{\n    o.Store({}, {salt}u);", OUT - 4);
    for (register, n) in part.enumerate() {
        for (k, u) in READS.iter().enumerate() {
            let at = 4 * (register * READS.len() + k);
            let read = if compares(n) {
                format!("t.SampleCmpLevelZero(s{register}, float2({u}, 0.5), 0.4)")
            } else {
                format!("t.SampleLevel(s{register}, float2({u}, 0.5), 0)")
            };
            let _ = writeln!(text, "    o.Store({at}, asuint({read}));");
        }
    }
    text.push_str("}\n");
    text
}

struct Bench {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    done: Cell<u64>,
    texture: ID3D12Resource,
    out: ID3D12Resource,
    back: ID3D12Resource,
    views: ID3D12DescriptorHeap,
}

fn text(e: windows::core::Error) -> String {
    e.to_string()
}

fn resource(
    device: &ID3D12Device,
    heap: D3D12_HEAP_TYPE,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> windows::core::Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
    let mut made = None;
    // SAFETY: descriptions and out pointer live through the call.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made)? };
    made.ok_or_else(windows::core::Error::empty)
}

fn buffer(flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: OUT,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    }
}

impl Bench {
    fn new(device: &ID3D12Device) -> Result<Self, String> {
        // SAFETY: isolated probe objects; upload resource lives until GPU copy completes.
        unsafe {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: 2,
                Format: DXGI_FORMAT_R32_FLOAT,
                Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
                ..buffer(D3D12_RESOURCE_FLAG_NONE)
            };
            let texture = resource(device, D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_COPY_DEST).map_err(text)?;
            let plain = buffer(D3D12_RESOURCE_FLAG_NONE);
            let upload = resource(device, D3D12_HEAP_TYPE_UPLOAD, &plain, D3D12_RESOURCE_STATE_GENERIC_READ).map_err(text)?;
            let back = resource(device, D3D12_HEAP_TYPE_READBACK, &plain, D3D12_RESOURCE_STATE_COPY_DEST).map_err(text)?;
            let written = buffer(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
            let out = resource(device, D3D12_HEAP_TYPE_DEFAULT, &written, D3D12_RESOURCE_STATE_COMMON).map_err(text)?;
            let views: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(text)?;
            device.CreateShaderResourceView(&texture, None, views.GetCPUDescriptorHandleForHeapStart());
            let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
            let queue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: kind, ..Default::default() })
                .map_err(text)?;
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind).map_err(text)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, kind, &allocator, None).map_err(text)?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(text)?;

            let mut at = std::ptr::null_mut();
            upload.Map(0, None, Some(&mut at)).map_err(text)?;
            at.cast::<[f32; 2]>().write_unaligned([0.25, 1.0]);
            upload.Unmap(0, None);
            let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
            device.GetCopyableFootprints(&desc, 0, 1, 0, Some(&mut footprint), None, None, None);
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(texture.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(upload.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
            };
            list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            drop((ManuallyDrop::into_inner(to.pResource), ManuallyDrop::into_inner(from.pResource)));
            list.ResourceBarrier(&[crate::host::transition(
                &texture,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )]);
            let bench = Bench {
                device: device.clone(),
                queue,
                allocator,
                list,
                fence,
                done: Cell::new(0),
                texture,
                out,
                back,
                views,
            };
            let ran = bench.execute();
            if ran.is_err() {
                bench.leak();
                std::mem::forget(upload);
            }
            ran.map(|()| bench)
        }
    }

    fn leak(&self) {
        std::mem::forget((
            self.queue.clone(),
            self.allocator.clone(),
            self.list.clone(),
            self.fence.clone(),
            self.texture.clone(),
            self.out.clone(),
            self.back.clone(),
            self.views.clone(),
        ));
    }

    fn execute(&self) -> Result<(), String> {
        // SAFETY: all referenced objects are held alive until fence completion (or leaked on timeout).
        unsafe {
            self.list.Close().map_err(text)?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast().map_err(text)?)]);
            let value = self.done.get() + 1;
            self.done.set(value);
            self.queue.Signal(&self.fence, value).map_err(text)?;
            let event = CreateEventW(None, false, false, None).map_err(text)?;
            let waited = self.fence.SetEventOnCompletion(value, event).map(|()| WaitForSingleObject(event, WAIT_MS));
            let _ = CloseHandle(event);
            match waited {
                Ok(WAIT_OBJECT_0) => self.device.GetDeviceRemovedReason().map_err(text),
                Ok(_) => Err("sampler order probe timed out".into()),
                Err(e) => Err(text(e)),
            }
        }
    }

    fn root(&self, part: std::ops::Range<usize>) -> windows::core::Result<ID3D12RootSignature> {
        let samplers: Vec<_> = part.enumerate().map(|(register, n)| super::samplers::desc(&TITLE[n], register as u32)).collect();
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 1,
            ..Default::default()
        };
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &range },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR::default() },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        super::samplers::root_signature(&self.device, &params, &samplers)
    }

    fn answers(
        &self,
        part: std::ops::Range<usize>,
        salt: u32,
        blob: Option<&[u8]>,
    ) -> Result<Option<(ID3D12PipelineState, Vec<u32>)>, String> {
        let count = part.len() * READS.len();
        let code = crate::host::compile(&source(part.clone(), salt), s!("main"), s!("cs_5_1")).map_err(text)?;
        let root = self.root(part).map_err(text)?;
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            CachedPSO: blob.map_or_else(Default::default, |b| D3D12_CACHED_PIPELINE_STATE {
                pCachedBlob: b.as_ptr().cast(),
                CachedBlobSizeInBytes: b.len(),
            }),
            ..Default::default()
        };
        // SAFETY: bytecode, root signature, and cached blob live through the call.
        let made = unsafe { self.device.CreateComputePipelineState::<ID3D12PipelineState>(&desc) };
        drop(ManuallyDrop::into_inner(desc.pRootSignature));
        let pipeline = match made {
            Ok(pipeline) => pipeline,
            Err(_) if blob.is_some() => return Ok(None),
            Err(e) => return Err(text(e)),
        };
        // SAFETY: probe resources outlive execution; readback buffer holds `OUT` bytes.
        unsafe {
            self.allocator.Reset().map_err(text)?;
            self.list.Reset(&self.allocator, &pipeline).map_err(text)?;
            self.list.SetComputeRootSignature(&root);
            self.list.SetDescriptorHeaps(&[Some(self.views.clone())]);
            self.list.SetComputeRootDescriptorTable(0, self.views.GetGPUDescriptorHandleForHeapStart());
            self.list.SetComputeRootUnorderedAccessView(1, self.out.GetGPUVirtualAddress());
            let turn = |from, to| crate::host::transition(&self.out, from, to);
            self.list.ResourceBarrier(&[turn(D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
            self.list.Dispatch(1, 1, 1);
            self.list.ResourceBarrier(&[turn(D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            self.list.CopyBufferRegion(&self.back, 0, &self.out, 0, OUT);
            self.list.ResourceBarrier(&[turn(D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON)]);
            if let Err(e) = self.execute() {
                self.leak();
                std::mem::forget((pipeline, root));
                return Err(e);
            }
            let mut at = std::ptr::null_mut();
            self.back.Map(0, None, Some(&mut at)).map_err(text)?;
            let words = std::slice::from_raw_parts(at.cast::<u32>(), OUT as usize / 4);
            let (answers, told) = (words[..count].to_vec(), words[OUT as usize / 4 - 1]);
            self.back.Unmap(0, None);
            if told != salt {
                return Err("sampler order probe shader did not write sentinel".into());
            }
            Ok(Some((pipeline, answers)))
        }
    }
}

impl Prover for Bench {
    fn prove(&self) -> Result<Proof, String> {
        let salt = super::samplers::run() as u32;
        let parts = PARTS
            .into_iter()
            .map(|part| {
                let (pipeline, answers) = self.answers(part, salt, None)?.ok_or("probe pipeline refused")?;
                // SAFETY: copy cached blob bytes before releasing COM reference.
                let blob = unsafe {
                    let blob: ID3DBlob = pipeline.GetCachedBlob().map_err(text)?;
                    std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec()
                };
                Ok(Part { answers, blob })
            })
            .collect::<Result<_, String>>()?;
        Ok(Proof { salt, parts })
    }

    fn holds(&self, proof: &Proof) -> Result<Option<bool>, String> {
        if proof.parts.len() != PARTS.len() {
            return Ok(None);
        }
        for (part, kept) in PARTS.into_iter().zip(&proof.parts) {
            match self.answers(part, proof.salt, Some(&kept.blob))? {
                None => return Ok(None),
                Some((_, answers)) if answers != kept.answers => return Ok(Some(false)),
                Some(_) => {}
            }
        }
        Ok(Some(true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("remono-sampler-order-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Run {
        numbering: u8,
        salt: u32,
        refuses: bool,
    }

    fn run(numbering: u8, salt: u32) -> Run {
        Run { numbering, salt, refuses: false }
    }

    impl Prover for Run {
        fn prove(&self) -> Result<Proof, String> {
            let part = Part { answers: vec![7, 8], blob: vec![self.numbering; 5] };
            Ok(Proof { salt: self.salt, parts: vec![part] })
        }

        fn holds(&self, proof: &Proof) -> Result<Option<bool>, String> {
            Ok((!self.refuses).then(|| proof.parts[0].blob == [self.numbering; 5]))
        }
    }

    #[test]
    fn a_run_finds_the_order_of_its_own_numbering_only() {
        let dir = Dir::new("find");
        let first = find(&dir.0, &run(0, 1)).unwrap();
        let other = find(&dir.0, &run(1, 2)).unwrap();
        assert_eq!((first.1, other.1), (0, 1));
        assert_ne!(first.0, other.0, "blobs of another numbering have other names");
        assert_eq!(find(&dir.0, &run(0, 3)).unwrap(), first, "found again in a later run");
        assert_eq!(find(&dir.0, &run(1, 4)).unwrap(), other);
        for n in 2..KEPT as u8 {
            assert_eq!(find(&dir.0, &run(n, 9)).unwrap().1, usize::from(n));
        }
        assert_eq!(find(&dir.0, &run(100, 9)).unwrap().0, Order::OwnRun, "no place left");
        assert_eq!(find(&dir.0, &run(0, 9)).unwrap(), first);
    }

    #[test]
    fn a_broken_or_refused_proof_is_made_anew() {
        let dir = Dir::new("broken");
        let first = find(&dir.0, &run(0, 1)).unwrap();
        let path = dir.0.join("sampler-order-0.bin");
        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, &whole[..whole.len() - 3]).unwrap();
        let second = find(&dir.0, &run(0, 2)).unwrap();
        assert_eq!(second.1, 0);
        assert_ne!(second.0, first.0);
        let third = find(&dir.0, &Run { refuses: true, ..run(0, 3) }).unwrap();
        assert_eq!(third.1, 0);
        assert_ne!(third.0, second.0);
        let files = std::fs::read_dir(&dir.0).unwrap().count();
        assert_eq!(files, 1, "no temporary file stays");
    }

    #[test]
    fn a_proof_reads_back_as_written() {
        let proof = Proof {
            salt: 77,
            parts: vec![
                Part { answers: vec![1, 2, 3], blob: vec![4; 9] },
                Part { answers: Vec::new(), blob: Vec::new() },
            ],
        };
        let bytes = proof.bytes();
        assert_eq!(Proof::parse(&bytes), Some(proof));
        for cut in 0..bytes.len() {
            assert_eq!(Proof::parse(&bytes[..cut]), None);
        }
    }

    #[test]
    fn the_check_reads_through_every_title_sampler_once() {
        assert_eq!(PARTS[0].start, 0);
        assert_eq!(PARTS[0].end, PARTS[1].start);
        assert_eq!(PARTS[1].end, TITLE.len());
        for part in PARTS {
            assert!(part.len() <= 16, "FXC cs_5_1 allows 16 sampler registers");
            assert!((part.len() * READS.len() * 4) < OUT as usize - 4);
            let text = source(part.clone(), 5);
            assert_eq!(text.matches(": register(s").count(), part.len());
            assert_eq!(text.matches("asuint(").count(), part.len() * READS.len());
        }
    }
}
