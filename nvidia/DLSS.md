# DLSS and DLSS Frame Generation on the NVIDIA fork

The NVIDIA fork keeps the title's FidelityFX path as the hook: the title's
FidelityFX upscaling dispatch becomes a Streamline DLSS dispatch, and its
presents become Streamline presents. The unified-memory layer is unchanged;
DLSS reads and writes the same title textures through it.

## Build

```sh
./setup.sh layer      # builds nvidia/um-layer/libvictory_um.so
./build.sh            # builds target/x86_64-pc-windows-msvc/release/victory.exe
```

On Arch with clang-cl 23, `build.sh`'s glued `/winsysroot$sdk` argument is
rejected and the spaced `-winsysroot $sdk` form works; that one-line change
is split into its own pull request per the review on issue #2. `setup.sh`
needed nothing here.

## What you must install

- Streamline's signed DLLs: `sl.interposer.dll`, `sl.dlss.dll` and
  `sl.dlss_g.dll` in one folder, given to `VICTORY_STREAMLINE_DIR`. Nothing
  of NVIDIA's is committed (its licence); the fork hooks the interposer
  itself and downloads nothing at run time.
- NVAPI: `nvapi64.dll` from `dxvk-nvapi` must be in the wine prefix.
  GE-Proton ships one, and every verified start here ran under
  GE-Proton 11-14 through `run.sh play` with `PROTON=` set. `setup.sh`
  does not install it today. Measured 2026-12-03 on an RTX 4090 with
  driver 620.73.04 on bare wine 11.23 (no NVAPI in the prefix): the
  interposer loads and the fork's own hooks work, but the system
  capabilities query fails ("getSystemCaps: NVAPI failed to
  initialize", driver 0.0.0) and the run reports `dlss=false`
  `framegen=false`. So `run.sh`'s direct-wine path cannot carry DLSS
  as things stand: until `setup.sh` puts `nvapi64.dll` in the prefix,
  DLSS runs through Proton.
- `VICTORY_FIDELITYFX_DIR` (optional): an AMD FidelityFX folder, see Run.

## Run

Pass settings after the mode; `run.sh` clears `VICTORY_*` from the environment
and applies the mode's arguments last:

```sh
PROTON=/path/to/GE-Proton11-14-x86_64 \
./run.sh play \
  VICTORY_THIN=1 \
  VICTORY_DLSS=1 VICTORY_DLSS_MODE=quality VICTORY_DLSS_PRESET=default \
  VICTORY_FRAMEGEN=1 VICTORY_FRAMEGEN_X=2 \
  VICTORY_STREAMLINE_DIR='Z:/path/to/streamline/bin/x64' \
  VICTORY_FIDELITYFX_DIR='Z:/path/to/AMD/FidelityFX' \
  VICTORY_OUTPUT=2560x1440 VICTORY_FFX_SCALE=0.75 \
  VICTORY_DISPLAY=windowed VICTORY_LOG=info
```

- `VICTORY_THIN=1` is required for frame generation (Streamline needs the
  line of submissions).
- `VICTORY_STREAMLINE_DIR` points at Streamline's `bin/x64` folder containing
  the signed `sl.interposer.dll`, `sl.dlss.dll` and `sl.dlss_g.dll`.
- `VICTORY_FIDELITYFX_DIR` is optional when the title's own FidelityFX loader
  is already the HLE one. If the folder has FSR 4.1, the fork takes the
  loader's exports over; a 3.x folder logs "no FSR 4.1 provider" but DLSS
  still takes the dispatch.
- `PROTON_USE_XALIA=0` is needed with GE-Proton on NVIDIA; without it Streamline's
  NVAPI reports "not supported" even on an RTX 4090. (A separate pull request
  proposes `env.sh` setting it by default on NVIDIA.)
- NVAPI: `nvapi64.dll` from `dxvk-nvapi` must be in the prefix; see
  "What you must install" above.
- Start with `--console series-x` as `run.sh play` does. This is the Series X
  visual profile, with ray tracing and the title's ray-tracing structure
  builder on (`VICTORY_BVH_BUILDER=1`, `VICTORY_BVH_IN_PLACE=1`).

The fork's test config is `foxhound-nv.sh`, which sets the same switches for a
1440p output and a 1920x1080 scene (`VICTORY_FFX_SCALE=0.75`).

## Checking without the title

```sh
PROTON=/path/to/GE-Proton11-14-x86_64 ./run.sh upscaler-check   # device + three seconds of presents
CHECK_PRESENT=0 ./run.sh upscaler-check                          # support report alone
```

Needs `VICTORY_STREAMLINE_DIR` (and `VICTORY_FIDELITYFX_DIR` for the FSR 3
diagnostic). It prints Streamline's own support report, the device
hand-over, DLSS's render sizes and the present result, and exits 1 when a
printed line reports "did not load", "NOT supported", "no host D3D12
device", "failed" or "needs". The `GAME` folder is not used by this mode.

## What was verified

On the free RTX 4090 (GPU 0, driver 620.73.04, GE-Proton 11-14, 2560x1440
output, Series X console profile):

```text
DLSS Frame Generation: the colour without the interface is copied in front of
the title's interface composite (first time) width=2560 height=1440

DLSS: upscaling recorded in place of the title's FidelityFX
  render=[1920, 1080] output=[2560, 1440] mode="quality" asked="quality"
  preset="default" hdr=true depth_inverted=true auto_exposure=true
  near=0.15 far=10000

DLSS Frame Generation: first frame with depth and motion vectors tagged
  interface_plane=false interface_free_copy=true depth_state=0xc0 motion_state=0xc0

slDLSSGGetState after the present n=0 status=0x0 presented=2 generate_max=1
```

So DLSS Quality is doing the upscale from the 0.75 render scale (1920x1080)
to 2560x1440, and frame generation is presenting two frames per title present
(`presented=2`) with a HUDless color copy. DLSS and FG report zero errors.

The title later hits a `0xc0000005` at its own image (reads near the top of
the title address space), including after the account picker and in the world.
That is the title/account runtime, not a DLSS or Streamline error; the same run
reaches the menu and enables DLSS/FG. A clean route with a real Xbox profile
and controller is still needed for an FPS measurement.

## Code changes

- `apps/victory/src/run.rs`: initializes Streamline before the GPU, sets
  `VICTORY_UPSCALER=7`, and binds the executable's imports through the
  FidelityFX interposer.
- `crates/victory-gpu/src/streamline.rs`, `streamline/`: DLSS upscaling in
  place of the title's FidelityFX dispatch; frame generation tags depth,
  motion, exposure and the HUDless color; Streamline proxy swap chain.
- `crates/victory-gpu/src/draw.rs`: copies the interface-free frame before
  the title's interface composite, so frame generation has a HUDless color.
- `nvidia/um-layer/um_layer.c`: CPU aliases are writable (the title writes
  through mappings it asks to read, as the console's memory is writable).
  Split into its own pull request per the review on issue #2, so it can be
  tested with DLSS off.
