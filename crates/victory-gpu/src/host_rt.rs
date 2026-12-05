//! Host ray-tracing structures, step 1 (`VICTORY_HOST_RT=1`, off by
//! default): the bottom levels the title builds whole or rehydrates are
//! built a second time by the host device, from the same geometries, into
//! memory of its own. The call still goes to the DLL as before, and nothing
//! reads the host's structures yet: no top levels and no rays (the later
//! steps of the plan). What this step shows is what building them costs:
//! time on the card, memory on it, and whether the driver takes it.
//!
//! **What is built.** A bottom level of triangle geometries whose index and
//! vertex formats the host takes as they are, and whose buffers lie in
//! title memory the card sees ([`crate::um::gpu_at`]). Counted and left to
//! the DLL alone:
//! - updates: the host's structure stays as it was last built;
//! - packed 16-bit indices (format 53) and quantised positions (format 16),
//!   which need decoding first;
//! - top levels.
//!
//! The builds are recorded on the host list behind the title's list, at the
//! title's call, between two barriers ([`crate::external::record`]).
//!
//! **Memory.** Destinations and scratch are ranges of a few large buffers
//! (64 MB each, or one the size of a larger structure): few allocations,
//! which spares the driver's table of mappings. Destinations take at most
//! [`DEST_MOST`] and scratch at most [`SCRATCH_MOST`]; past that a build is
//! left out (counted). A structure built over at the same address, and every
//! scratch range, is given back once the submissions that may use it have
//! finished ([`crate::host::retire`]).
//!
//! **Out of the game.** `VICTORY_HOST_RT_CAPTURE=<dir>` (with `report` or
//! `1`) writes the first bottom levels the host would build, with their
//! buffers' bytes, to `<dir>`. The ignored test
//! `probe_builds_captured_bottom_levels` builds them on the PC's GPU with
//! this module's own code (`VICTORY_HOST_RT_PROBE=<dir>`).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::Interface;

use crate::rt_report::{
    Geometry, MOST_GEOMETRIES, PRESENT, Refusal, buffers, component, geometry, header,
    host_geometry, read,
};

/// D3D12's flag of an update.
const UPDATE: u32 = 0x20;

/// Why a bottom level is not built by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Skip {
    Top,
    Update,
    Packed,
    Refused(Refusal),
    NotSeenByCard,
    Unaligned,
    Empty,
}

/// One geometry as the host builds it: the title's description, and the
/// host GPU addresses of its transform, index buffer and vertex buffer (0
/// for none).
pub(crate) struct Placed {
    pub(crate) g: Geometry,
    pub(crate) at: [u64; 3],
}

fn packed(g: &Geometry) -> bool {
    g.index_format == 53 || g.vertex_format == 16
}

/// The bytes of one vertex of `format` that the host reads.
fn element(format: u32) -> Option<u64> {
    match format {
        6 => Some(12),
        16 | 10 | 11 | 13 => Some(8),
        24 | 28 | 31 | 34 | 35 | 37 => Some(4),
        49 | 51 => Some(2),
        _ => None,
    }
}

/// The bytes the host reads of a geometry's transform, index buffer and
/// vertex buffer.
pub(crate) fn lengths(g: &Geometry) -> Option<[u64; 3]> {
    let index = match g.index_format {
        0 => 0,
        57 => 2 * u64::from(g.indices),
        42 => 4 * u64::from(g.indices),
        _ => return None,
    };
    let vertex = match g.vertices {
        0 => 0,
        n => u64::from(n - 1) * g.stride + element(g.vertex_format)?,
    };
    Some([if g.transform { 48 } else { 0 }, index, vertex])
}

/// The host's description of a geometry, with its buffers' addresses.
pub(crate) fn host_desc(p: &Placed) -> Result<D3D12_RAYTRACING_GEOMETRY_DESC, Skip> {
    if packed(&p.g) {
        return Err(Skip::Packed);
    }
    let mut d = host_geometry(&p.g, PRESENT).map_err(Skip::Refused)?;
    let [transform, index, vertex] = p.at;
    let index_size = if p.g.index_format == 57 { 2 } else { 4 };
    let comp = component(p.g.vertex_format).unwrap_or(1);
    if transform % 16 != 0 || index % index_size != 0 || vertex % comp != 0 {
        return Err(Skip::Unaligned);
    }
    // SAFETY: `host_geometry` describes triangles.
    let mut t = unsafe { d.Anonymous.Triangles };
    t.Transform3x4 = transform;
    t.IndexBuffer = index;
    t.VertexBuffer.StartAddress = vertex;
    d.Anonymous = D3D12_RAYTRACING_GEOMETRY_DESC_0 { Triangles: t };
    Ok(d)
}

/// One bottom level to build: its flags (without an update's) and its
/// geometries as the host builds them.
pub(crate) struct Job {
    pub(crate) flags: u32,
    pub(crate) descs: Vec<D3D12_RAYTRACING_GEOMETRY_DESC>,
    pub(crate) triangles: u64,
}

pub(crate) fn inputs(job: &Job) -> D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
    D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(job.flags as i32),
        NumDescs: job.descs.len() as u32,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
            pGeometryDescs: job.descs.as_ptr(),
        },
    }
}

/// The host's sizes of a job's structure and of its scratch.
pub(crate) fn sizes(device: &ID3D12Device5, job: &Job) -> [u64; 2] {
    let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    let inputs = inputs(job);
    // SAFETY: inputs whose descriptions live through the call.
    unsafe { device.GetRaytracingAccelerationStructurePrebuildInfo(&inputs, &mut info) };
    [info.ResultDataMaxSizeInBytes, info.ScratchDataSizeInBytes]
}

/// Records the build of `job` at `dest` with `scratch` (host addresses).
pub(crate) fn record_one(list: &ID3D12GraphicsCommandList4, job: &Job, dest: u64, scratch: u64) {
    let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
        DestAccelerationStructureData: dest,
        Inputs: inputs(job),
        SourceAccelerationStructureData: 0,
        ScratchAccelerationStructureData: scratch,
    };
    // SAFETY: an open list; the descriptions live through the call, the
    // destination and scratch are ranges of buffers that outlive the list's
    // submission.
    unsafe { list.BuildRaytracingAccelerationStructure(&desc, None) };
}

pub(crate) fn uav_barrier(list: &ID3D12GraphicsCommandList4) {
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        ..Default::default()
    };
    // SAFETY: an open list; the barrier names no resource.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// A title geometry at `g`, with the card's addresses of its buffers.
fn place(g: u64) -> Result<Placed, Skip> {
    let geometry = geometry(g).map_err(Skip::Refused)?;
    if packed(&geometry) {
        return Err(Skip::Packed);
    }
    host_geometry(&geometry, PRESENT).map_err(Skip::Refused)?;
    let titles = buffers(g).ok_or(Skip::Refused(Refusal::Unreadable))?;
    let lens = lengths(&geometry).ok_or(Skip::Refused(Refusal::VertexFormat))?;
    let mut at = [0; 3];
    for i in 0..3 {
        if lens[i] == 0 {
            continue;
        }
        if titles[i] == 0 {
            return Err(Skip::Refused(Refusal::Unreadable));
        }
        at[i] = crate::um::gpu_at(titles[i], lens[i]).ok_or(Skip::NotSeenByCard)?;
    }
    Ok(Placed { g: geometry, at })
}

/// The bottom level of the inputs at `inputs`, as the host builds it.
fn plan(inputs: u64) -> Result<Job, Skip> {
    let h = header(inputs).map_err(Skip::Refused)?;
    if h.top {
        return Err(Skip::Top);
    }
    if h.flags & UPDATE != 0 {
        return Err(Skip::Update);
    }
    if h.count == 0 || h.count > MOST_GEOMETRIES {
        return Err(Skip::Empty);
    }
    let mut descs = Vec::with_capacity(h.count as usize);
    let mut triangles = 0;
    for i in 0..u64::from(h.count) {
        let p = place(h.descs + i * 56)?;
        triangles += triangles_of(&p.g);
        descs.push(host_desc(&p)?);
    }
    Ok(Job {
        flags: h.flags,
        descs,
        triangles,
    })
}

fn triangles_of(g: &Geometry) -> u64 {
    u64::from(if g.index_format == 0 {
        g.vertices
    } else {
        g.indices
    }) / 3
}

/// The size of one buffer of an arena, unless a structure needs more.
const CHUNK: u64 = 64 << 20;
/// D3D12's alignment of a structure and of its scratch.
const ALIGN: u64 = 256;
/// The most the destinations' and the scratch's buffers take on the card.
const DEST_MOST: u64 = 1536 << 20;
const SCRATCH_MOST: u64 = 512 << 20;

/// The free ranges of one buffer: first fit, joined again when given back.
pub(crate) struct Spaces {
    len: u64,
    free: BTreeMap<u64, u64>,
}

impl Spaces {
    pub(crate) fn new(len: u64) -> Self {
        Self {
            len,
            free: BTreeMap::from([(0, len)]),
        }
    }

    pub(crate) fn take(&mut self, len: u64) -> Option<u64> {
        let (&at, &free) = self.free.iter().find(|&(_, &free)| free >= len)?;
        self.free.remove(&at);
        if free > len {
            self.free.insert(at + len, free - len);
        }
        Some(at)
    }

    pub(crate) fn give(&mut self, at: u64, len: u64) {
        let (mut start, mut end) = (at, at + len);
        if let Some((&before, &l)) = self.free.range(..at).next_back()
            && before + l == at
        {
            self.free.remove(&before);
            start = before;
        }
        if let Some(l) = self.free.remove(&end) {
            end += l;
        }
        self.free.insert(start, end - start);
    }

    pub(crate) fn free(&self) -> u64 {
        self.free.values().sum()
    }
}

/// A range of one of an arena's buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Range {
    chunk: u32,
    at: u64,
    len: u64,
}

/// Buffers of the host's own on the card, in one state, handed out in
/// ranges.
pub(crate) struct Arena {
    state: D3D12_RESOURCE_STATES,
    most: u64,
    chunks: Vec<(ID3D12Resource, u64, Spaces)>,
}

impl Arena {
    pub(crate) fn new(state: D3D12_RESOURCE_STATES, most: u64) -> Self {
        Self {
            state,
            most,
            chunks: Vec::new(),
        }
    }

    /// A range of `len` bytes and its host address; a new buffer when none
    /// has room, while the arena stays within its most.
    pub(crate) fn take(&mut self, device: &ID3D12Device, len: u64) -> Option<(Range, u64)> {
        let len = len.max(1).next_multiple_of(ALIGN);
        for (i, (_, gpu, spaces)) in self.chunks.iter_mut().enumerate() {
            if let Some(at) = spaces.take(len) {
                return Some((
                    Range {
                        chunk: i as u32,
                        at,
                        len,
                    },
                    *gpu + at,
                ));
            }
        }
        let size = len.max(CHUNK);
        if self.bytes() + size > self.most {
            return None;
        }
        let buffer = buffer(device, size, self.state)?;
        // SAFETY: a buffer just made.
        let gpu = unsafe { buffer.GetGPUVirtualAddress() };
        let mut spaces = Spaces::new(size);
        let at = spaces.take(len)?;
        self.chunks.push((buffer, gpu, spaces));
        Some((
            Range {
                chunk: self.chunks.len() as u32 - 1,
                at,
                len,
            },
            gpu + at,
        ))
    }

    pub(crate) fn give(&mut self, r: Range) {
        if let Some((_, _, spaces)) = self.chunks.get_mut(r.chunk as usize) {
            spaces.give(r.at, r.len);
        }
    }

    /// The bytes of its buffers, and of those the bytes handed out.
    pub(crate) fn bytes(&self) -> u64 {
        self.chunks.iter().map(|(_, _, s)| s.len).sum()
    }

    pub(crate) fn used(&self) -> u64 {
        self.chunks.iter().map(|(_, _, s)| s.len - s.free()).sum()
    }
}

/// A buffer on the card that shaders may write, in `state`.
fn buffer(
    device: &ID3D12Device,
    size: u64,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let desc = buffer_desc(size, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    let mut out: Option<ID3D12Resource> = None;
    // SAFETY: descriptions of a plain buffer.
    let made = unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut out)
    };
    if let Err(e) = made {
        tracing::warn!(size, error = %e, "host ray tracing: no buffer for structures");
    }
    out
}

pub(crate) fn buffer_desc(size: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    }
}

/// The host's structures: its arenas, and what stands at each title
/// destination.
struct Host {
    dests: Arena,
    scratch: Arena,
    standing: HashMap<u64, Range>,
}

static HOST: Mutex<Option<Host>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Host>> {
    HOST.lock().unwrap_or_else(|e| e.into_inner())
}

fn host_of(guard: &mut Option<Host>) -> &mut Host {
    guard.get_or_insert_with(|| Host {
        dests: Arena::new(
            D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
            DEST_MOST,
        ),
        scratch: Arena::new(D3D12_RESOURCE_STATE_UNORDERED_ACCESS, SCRATCH_MOST),
        standing: HashMap::new(),
    })
}

/// A range given back when dropped: handed to [`crate::host::retire`], so
/// once the submissions that may use it have finished. Never dropped with
/// [`HOST`] held.
struct Lent {
    range: Range,
    scratch: bool,
}

impl Drop for Lent {
    fn drop(&mut self) {
        let mut guard = lock();
        if let Some(h) = guard.as_mut() {
            if self.scratch {
                h.scratch.give(self.range);
            } else {
                h.dests.give(self.range);
            }
        }
    }
}

const BUILT: usize = 0;
const REHYDRATED: usize = 1;
const GEOMETRIES: usize = 2;
const TRIANGLES: usize = 3;
const TOP: usize = 4;
const UPDATES: usize = 5;
const PACKED: usize = 6;
const REFUSED: usize = 7;
const NOT_SEEN: usize = 8;
const UNALIGNED: usize = 9;
const EMPTY: usize = 10;
const NO_LIST: usize = 11;
const NO_ROOM: usize = 12;
const REPLACED: usize = 13;
const DROPPED: usize = 14;
static COUNTS: [AtomicU64; 15] = [const { AtomicU64::new(0) }; 15];

fn count(what: usize, n: u64) {
    COUNTS[what].fetch_add(n, Relaxed);
}

fn skipped(skip: Skip) {
    count(
        match skip {
            Skip::Top => TOP,
            Skip::Update => UPDATES,
            Skip::Packed => PACKED,
            Skip::Refused(_) => REFUSED,
            Skip::NotSeenByCard => NOT_SEEN,
            Skip::Unaligned => UNALIGNED,
            Skip::Empty => EMPTY,
        },
        1,
    );
}

/// A build call (`rehydrate`: a rehydrate call, 48-byte descriptions;
/// else 80-byte ones, the destination first, the inputs after it) on the
/// title's `list`: captured ([`capture`]) when asked, and with `=1` every
/// bottom level of it the host can build built by the host as well.
pub fn seen(list: usize, count_of: u32, descs: u64, rehydrate: bool) {
    if !crate::rt_report::on() || descs == 0 {
        return;
    }
    let stride = if rehydrate { 48 } else { 80 };
    let each = |f: &mut dyn FnMut(u64, u64)| {
        for i in 0..u64::from(count_of.min(4096)) {
            let d = descs + i * stride;
            if let Some(dest) = read::<u64>(d).filter(|&a| a != 0) {
                f(dest, d + 8);
            }
        }
    };
    if capture_dir().is_some() {
        each(&mut |_, inputs| capture(inputs));
    }
    if !crate::rt_report::builds() || list == 0 {
        return;
    }
    let Some(device) = crate::rt_report::device() else {
        return;
    };
    let mut jobs = Vec::new();
    let mut dropped = Vec::new();
    each(&mut |dest, inputs| match plan(inputs) {
        Ok(job) => jobs.push((dest, job)),
        Err(skip) => {
            skipped(skip);
            // A structure the title builds anew where the host's stood,
            // and the host does not build: the host's goes.
            if !matches!(skip, Skip::Update | Skip::Top) {
                dropped.push(dest);
            }
        }
    });
    let mut gone = Vec::new();
    let mut ready = Vec::new();
    {
        let mut guard = lock();
        let h = host_of(&mut guard);
        for dest in dropped {
            if let Some(range) = h.standing.remove(&dest) {
                count(DROPPED, 1);
                gone.push(Lent {
                    range,
                    scratch: false,
                });
            }
        }
        for (dest, job) in jobs {
            let [result, scratch] = sizes(&device, &job);
            if result == 0 {
                skipped(Skip::Refused(Refusal::Layout));
                continue;
            }
            let Some(d) = h.dests.take(&device, result) else {
                count(NO_ROOM, 1);
                continue;
            };
            let Some(s) = h.scratch.take(&device, scratch) else {
                h.dests.give(d.0);
                count(NO_ROOM, 1);
                continue;
            };
            ready.push((dest, job, d, s));
        }
    }
    let recorded = !ready.is_empty()
        && crate::external::record(list as crate::object::This, |rec| {
            let Ok(l) = rec.commands().cast::<ID3D12GraphicsCommandList4>() else {
                return false;
            };
            uav_barrier(&l);
            for (_, job, d, s) in &ready {
                record_one(&l, job, d.1, s.1);
            }
            uav_barrier(&l);
            true
        })
        .unwrap_or(false);
    {
        let mut guard = lock();
        let h = host_of(&mut guard);
        for (dest, job, d, s) in ready {
            if !recorded {
                h.dests.give(d.0);
                h.scratch.give(s.0);
                count(NO_LIST, 1);
                continue;
            }
            count(if rehydrate { REHYDRATED } else { BUILT }, 1);
            count(GEOMETRIES, job.descs.len() as u64);
            count(TRIANGLES, job.triangles);
            gone.push(Lent {
                range: s.0,
                scratch: true,
            });
            if let Some(range) = h.standing.insert(dest, d.0) {
                count(REPLACED, 1);
                gone.push(Lent {
                    range,
                    scratch: false,
                });
            }
        }
    }
    for lent in gone {
        crate::host::retire(lent);
    }
    report();
}

/// Every 10 s: what the host built, what it left out and why, and its
/// memory.
fn report() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    let next = NEXT.load(Relaxed);
    if now < next
        || NEXT
            .compare_exchange(next, now + 10_000, Relaxed, Relaxed)
            .is_err()
    {
        return;
    }
    let (standing, used, dests, scratch_used, scratch) = {
        let guard = lock();
        guard.as_ref().map_or((0, 0, 0, 0, 0), |h| {
            (
                h.standing.len(),
                h.dests.used(),
                h.dests.bytes(),
                h.scratch.used(),
                h.scratch.bytes(),
            )
        })
    };
    let c = COUNTS.each_ref().map(|n| n.load(Relaxed));
    let mb = |b: u64| b >> 20;
    tracing::info!(
        built = c[BUILT],
        rehydrated = c[REHYDRATED],
        geometries = c[GEOMETRIES],
        triangles = c[TRIANGLES],
        standing,
        structures_mb = mb(used),
        structure_buffers_mb = mb(dests),
        scratch_mb = mb(scratch_used),
        scratch_buffers_mb = mb(scratch),
        left_top = c[TOP],
        left_update = c[UPDATES],
        left_packed = c[PACKED],
        left_refused = c[REFUSED],
        left_not_seen_by_card = c[NOT_SEEN],
        left_unaligned = c[UNALIGNED],
        left_empty = c[EMPTY],
        left_no_list = c[NO_LIST],
        left_no_room = c[NO_ROOM],
        replaced = c[REPLACED],
        dropped = c[DROPPED],
        "host ray tracing: bottom levels the host built as well (VICTORY_HOST_RT=1; counts since the start)"
    );
}

/// `VICTORY_HOST_RT_CAPTURE=<dir>`: where captured bottom levels go.
fn capture_dir() -> Option<&'static PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = PathBuf::from(std::env::var_os("VICTORY_HOST_RT_CAPTURE")?);
        let made = std::fs::create_dir_all(&dir);
        tracing::info!(dir = %dir.display(), ok = made.is_ok(), "host ray tracing: bottom levels captured (VICTORY_HOST_RT_CAPTURE)");
        made.ok().map(|()| dir)
    })
    .as_ref()
}

/// Bottom levels captured at most, their bytes at most, and one's at most.
const CAPTURE_MOST: u64 = 200;
const CAPTURE_BYTES: u64 = 256 << 20;
const CAPTURE_ONE: u64 = 32 << 20;
static CAPTURED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Writes the bottom level of the inputs at `inputs`, with its buffers'
/// bytes as the title memory holds them now, when the host would build it.
fn capture(inputs: u64) {
    if CAPTURED[0].load(Relaxed) >= CAPTURE_MOST || CAPTURED[1].load(Relaxed) >= CAPTURE_BYTES {
        return;
    }
    let Some(dir) = capture_dir() else {
        return;
    };
    let Ok(h) = header(inputs) else {
        return;
    };
    if h.top || h.flags & UPDATE != 0 || h.count == 0 || h.count > MOST_GEOMETRIES {
        return;
    }
    let mut geometries = Vec::new();
    let mut bytes = 0;
    for i in 0..u64::from(h.count) {
        let g = h.descs + i * 56;
        let (Ok(geometry), Some(titles)) = (geometry(g), buffers(g)) else {
            return;
        };
        if packed(&geometry) || host_geometry(&geometry, PRESENT).is_err() {
            return;
        }
        let Some(lens) = lengths(&geometry) else {
            return;
        };
        bytes += lens.iter().sum::<u64>();
        if bytes > CAPTURE_ONE {
            return;
        }
        let mut blobs: [Vec<u8>; 3] = Default::default();
        for k in 0..3 {
            if lens[k] == 0 {
                continue;
            }
            let mut blob = vec![0u8; lens[k] as usize];
            // SAFETY: a buffer of `len` bytes; the title address is read
            // with faults caught.
            if titles[k] == 0
                || !unsafe {
                    crate::safecopy::read_wc(blob.as_mut_ptr(), titles[k] as *const u8, blob.len())
                }
            {
                return;
            }
            blobs[k] = blob;
        }
        geometries.push((geometry, blobs));
    }
    let n = CAPTURED[0].fetch_add(1, Relaxed);
    if n >= CAPTURE_MOST {
        return;
    }
    CAPTURED[1].fetch_add(bytes, Relaxed);
    let _ = std::fs::write(
        dir.join(format!("{n:04}.vrt")),
        encode(h.flags, &geometries),
    );
}

const MAGIC: &[u8; 4] = b"VRT1";

/// A captured bottom level: `VRT1`, flags, count, then each geometry's
/// fields and its transform's, index buffer's and vertex buffer's bytes
/// (each a length, then the bytes; little-endian).
pub(crate) fn encode(flags: u32, geometries: &[(Geometry, [Vec<u8>; 3])]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend(flags.to_le_bytes());
    out.extend((geometries.len() as u32).to_le_bytes());
    for (g, blobs) in geometries {
        for v in [
            g.flags,
            g.index_format,
            g.vertex_format,
            g.indices,
            g.vertices,
            u32::from(g.transform),
        ] {
            out.extend(v.to_le_bytes());
        }
        out.extend(g.stride.to_le_bytes());
        for b in blobs {
            out.extend((b.len() as u64).to_le_bytes());
            out.extend(b);
        }
    }
    out
}

pub(crate) type Captured = (u32, Vec<(Geometry, [Vec<u8>; 3])>);

fn take<'a>(bytes: &'a [u8], at: &mut usize, n: usize) -> Option<&'a [u8]> {
    let s = bytes.get(*at..at.checked_add(n)?)?;
    *at += n;
    Some(s)
}

pub(crate) fn decode(bytes: &[u8]) -> Option<Captured> {
    let mut at = 0usize;
    let mut take = |n: usize| take(bytes, &mut at, n);
    if take(4)? != MAGIC {
        return None;
    }
    let word = |s: &[u8]| u32::from_le_bytes(s.try_into().unwrap());
    let long = |s: &[u8]| u64::from_le_bytes(s.try_into().unwrap());
    let flags = word(take(4)?);
    let count = word(take(4)?);
    let mut geometries = Vec::new();
    for _ in 0..count {
        let mut v = [0u32; 6];
        for x in &mut v {
            *x = word(take(4)?);
        }
        let stride = long(take(8)?);
        let mut blobs: [Vec<u8>; 3] = Default::default();
        for b in &mut blobs {
            let len = long(take(8)?) as usize;
            *b = take(len)?.to_vec();
        }
        geometries.push((
            Geometry {
                flags: v[0],
                index_format: v[1],
                vertex_format: v[2],
                indices: v[3],
                vertices: v[4],
                transform: v[5] != 0,
                stride,
            },
            blobs,
        ));
    }
    Some((flags, geometries))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> Geometry {
        Geometry {
            flags: 1,
            transform: false,
            index_format: 57,
            vertex_format: 6,
            indices: 6,
            vertices: 4,
            stride: 16,
        }
    }

    #[test]
    fn ranges_are_taken_first_fit_and_joined_when_given_back() {
        let mut s = Spaces::new(1024);
        assert_eq!(s.take(256), Some(0));
        assert_eq!(s.take(256), Some(256));
        assert_eq!(s.take(512), Some(512));
        assert_eq!(s.take(1), None);
        s.give(256, 256);
        s.give(0, 256);
        assert_eq!(s.free(), 512);
        assert_eq!(s.take(512), Some(0));
        s.give(512, 512);
        s.give(0, 512);
        assert_eq!(s.free.len(), 1);
        assert_eq!(s.take(1024), Some(0));
    }

    #[test]
    fn a_geometry_reads_its_buffers_bytes_and_no_more() {
        assert_eq!(lengths(&plain()), Some([0, 12, 3 * 16 + 12]));
        let g = Geometry {
            transform: true,
            index_format: 0,
            vertex_format: 10,
            stride: 8,
            ..plain()
        };
        assert_eq!(lengths(&g), Some([48, 0, 3 * 8 + 8]));
        let none = Geometry {
            vertices: 0,
            ..plain()
        };
        assert_eq!(lengths(&none), Some([0, 12, 0]));
        assert_eq!(
            lengths(&Geometry {
                index_format: 53,
                ..plain()
            }),
            None
        );
    }

    #[test]
    fn the_host_builds_from_the_cards_addresses_and_leaves_out_what_needs_decoding() {
        let p = Placed {
            g: plain(),
            at: [0, 0x1000, 0x2000],
        };
        let d = host_desc(&p).unwrap();
        // SAFETY: a triangles description, made above.
        let t = unsafe { d.Anonymous.Triangles };
        assert_eq!(
            (t.IndexBuffer, t.VertexBuffer.StartAddress),
            (0x1000, 0x2000)
        );
        assert_eq!((t.IndexCount, t.VertexCount, t.Transform3x4), (6, 4, 0));
        let odd = Placed {
            g: plain(),
            at: [0, 0x1001, 0x2000],
        };
        assert_eq!(host_desc(&odd).err(), Some(Skip::Unaligned));
        let packed = Placed {
            g: Geometry {
                index_format: 53,
                ..plain()
            },
            at: [0, 0x1000, 0x2000],
        };
        assert_eq!(host_desc(&packed).err(), Some(Skip::Packed));
    }

    #[test]
    fn updates_and_top_levels_are_left_to_the_dll() {
        let mut inputs = [0u8; 24];
        assert_eq!(plan(inputs.as_ptr() as u64).err(), Some(Skip::Top));
        inputs[0..4].copy_from_slice(&1u32.to_le_bytes());
        inputs[4..8].copy_from_slice(&(UPDATE | 2).to_le_bytes());
        inputs[8..12].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(plan(inputs.as_ptr() as u64).err(), Some(Skip::Update));
        inputs[4..8].copy_from_slice(&2u32.to_le_bytes());
        inputs[8..12].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(plan(inputs.as_ptr() as u64).err(), Some(Skip::Empty));
    }

    #[test]
    fn a_geometrys_buffers_are_read_where_the_title_puts_them() {
        let mut g = [0u8; 56];
        g[8..16].copy_from_slice(&0x10u64.to_le_bytes());
        g[32..40].copy_from_slice(&0x20u64.to_le_bytes());
        g[40..48].copy_from_slice(&0x30u64.to_le_bytes());
        assert_eq!(buffers(g.as_ptr() as u64), Some([0x10, 0x20, 0x30]));
    }

    #[test]
    fn a_capture_reads_back_as_written() {
        let blobs = [vec![], vec![1, 2, 3, 4], vec![9; 60]];
        let bytes = encode(2, &[(plain(), blobs.clone())]);
        let (flags, back) = decode(&bytes).unwrap();
        assert_eq!(flags, 2);
        assert_eq!(back, vec![(plain(), blobs)]);
        assert!(decode(&bytes[..bytes.len() - 1]).is_none());
        assert!(decode(b"VRT0").is_none());
    }

    /// Builds the bottom levels a run captured (`VICTORY_HOST_RT_CAPTURE`)
    /// on the PC's GPU with this module's code: each from its buffers'
    /// bytes in an upload buffer, 16 to a submission, and each one's size
    /// as the card tells it afterwards.
    #[test]
    #[ignore = "needs the PC's GPU and a capture: VICTORY_HOST_RT_PROBE=<dir>"]
    fn probe_builds_captured_bottom_levels() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        let Some(dir) = std::env::var_os("VICTORY_HOST_RT_PROBE") else {
            return;
        };
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "vrt"))
            .collect();
        files.sort();
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain device creation.
        unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.unwrap();
        let device = device.unwrap();
        let d5: ID3D12Device5 = device.cast().unwrap();
        // SAFETY: plain object creation and use of one list on one thread;
        // every buffer named lives until the fence says the card is done.
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .unwrap();
            let allocator: ID3D12CommandAllocator = device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .unwrap();
            let list: ID3D12GraphicsCommandList4 = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)
                .unwrap();
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let mut dests = Arena::new(
                D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
                DEST_MOST,
            );
            let mut scratch = Arena::new(D3D12_RESOURCE_STATE_UNORDERED_ACCESS, SCRATCH_MOST);
            let n = files.len().max(1) as u64;
            let post = buffer(&device, 8 * n, D3D12_RESOURCE_STATE_UNORDERED_ACCESS).unwrap();
            let readback = {
                let heap = D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_READBACK,
                    ..Default::default()
                };
                let mut out: Option<ID3D12Resource> = None;
                device
                    .CreateCommittedResource(
                        &heap,
                        D3D12_HEAP_FLAG_NONE,
                        &buffer_desc(8 * n, D3D12_RESOURCE_FLAG_NONE),
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut out,
                    )
                    .unwrap();
                out.unwrap()
            };
            let mut fenced = 0u64;
            let mut wait = |list: &ID3D12GraphicsCommandList4| {
                list.Close().unwrap();
                queue.ExecuteCommandLists(&[Some(list.cast::<ID3D12CommandList>().unwrap())]);
                fenced += 1;
                queue.Signal(&fence, fenced).unwrap();
                fence.SetEventOnCompletion(fenced, windows::Win32::Foundation::HANDLE::default()).unwrap();
                allocator.Reset().unwrap();
                list.Reset(&allocator, None).unwrap();
            };
            let (mut built, mut left, mut geometries, mut triangles, mut host_bytes) =
                (0u64, 0u64, 0u64, 0u64, 0u64);
            let mut held = Vec::new();
            let mut ms = 0f64;
            let mut batch_ms = std::time::Instant::now();
            for (i, path) in files.iter().enumerate() {
                let (flags, captured) = decode(&std::fs::read(path).unwrap()).unwrap();
                let total: u64 = captured
                    .iter()
                    .flat_map(|(_, b)| b.iter().map(|b| (b.len() as u64).next_multiple_of(ALIGN)))
                    .sum();
                let upload = {
                    let heap = D3D12_HEAP_PROPERTIES {
                        Type: D3D12_HEAP_TYPE_UPLOAD,
                        ..Default::default()
                    };
                    let mut out: Option<ID3D12Resource> = None;
                    device
                        .CreateCommittedResource(
                            &heap,
                            D3D12_HEAP_FLAG_NONE,
                            &buffer_desc(total.max(ALIGN), D3D12_RESOURCE_FLAG_NONE),
                            D3D12_RESOURCE_STATE_GENERIC_READ,
                            None,
                            &mut out,
                        )
                        .unwrap();
                    out.unwrap()
                };
                let base = upload.GetGPUVirtualAddress();
                let mut cpu = std::ptr::null_mut();
                upload.Map(0, None, Some(&mut cpu)).unwrap();
                let mut offset = 0u64;
                let mut descs = Vec::new();
                let mut refused = None;
                for (g, blobs) in &captured {
                    let mut at = [0u64; 3];
                    for k in 0..3 {
                        if blobs[k].is_empty() {
                            continue;
                        }
                        std::ptr::copy_nonoverlapping(
                            blobs[k].as_ptr(),
                            cpu.cast::<u8>().add(offset as usize),
                            blobs[k].len(),
                        );
                        at[k] = base + offset;
                        offset += (blobs[k].len() as u64).next_multiple_of(ALIGN);
                    }
                    match host_desc(&Placed { g: *g, at }) {
                        Ok(d) => descs.push(d),
                        Err(e) => refused = Some(e),
                    }
                    triangles += triangles_of(g);
                }
                upload.Unmap(0, None);
                if let Some(e) = refused {
                    println!("{}: left out: {e:?}", path.display());
                    left += 1;
                    continue;
                }
                geometries += descs.len() as u64;
                let job = Job {
                    flags,
                    descs,
                    triangles: 0,
                };
                let [result, need] = sizes(&d5, &job);
                let (Some(d), Some(s)) = (dests.take(&device, result), scratch.take(&device, need))
                else {
                    println!("{}: no room ({result} + {need} bytes)", path.display());
                    left += 1;
                    continue;
                };
                host_bytes += d.0.len;
                record_one(&list, &job, d.1, s.1);
                uav_barrier(&list);
                let info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC {
                    DestBuffer: post.GetGPUVirtualAddress() + 8 * i as u64,
                    InfoType: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_CURRENT_SIZE,
                };
                list.EmitRaytracingAccelerationStructurePostbuildInfo(&info, &[d.1]);
                held.push((upload, s.0));
                built += 1;
                if held.len() == 16 {
                    wait(&list);
                    ms += batch_ms.elapsed().as_secs_f64() * 1e3;
                    for (_, s) in held.drain(..) {
                        scratch.give(s);
                    }
                    batch_ms = std::time::Instant::now();
                }
            }
            list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                        pResource: std::mem::ManuallyDrop::new(Some(post.clone())),
                        Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                        StateBefore: D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                    }),
                },
                ..Default::default()
            }]);
            list.CopyBufferRegion(&readback, 0, &post, 0, 8 * n);
            wait(&list);
            ms += batch_ms.elapsed().as_secs_f64() * 1e3;
            drop(held);
            let removed = device.GetDeviceRemovedReason();
            let mut cpu = std::ptr::null_mut();
            readback.Map(0, None, Some(&mut cpu)).unwrap();
            let sizes_back = std::slice::from_raw_parts(cpu.cast::<u64>(), n as usize).to_vec();
            readback.Unmap(0, None);
            let zero = sizes_back
                .iter()
                .take(files.len())
                .filter(|&&s| s == 0)
                .count() as u64;
            let told: u64 = sizes_back.iter().sum();
            println!(
                "probe: {} files, built {built}, left out {left}, geometries {geometries}, triangles {triangles}, \
                 host bytes {} MB (as the card tells: {} MB), size 0 told {zero} (left out ones count too), \
                 {ms:.1} ms with uploads and waits, structure buffers {} MB, scratch buffers {} MB, removed {removed:?}",
                files.len(),
                host_bytes >> 20,
                told >> 20,
                dests.bytes() >> 20,
                scratch.bytes() >> 20,
            );
            assert!(removed.is_ok());
            assert!(built > 0);
            assert_eq!(zero, left);
        }
    }
}
