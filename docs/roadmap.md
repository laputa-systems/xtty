# XTTY — additive fleet terminal and dual-implementation qualification

## Status

### Hardware trials

XTTY is selected for macOS and Laputa Workstation. Retain Ghostty as a
comparison and keep the static software fallback. OpenGL retirement is
suspended pending the [native comparison](https://github.com/joshuarli/ghostty/blob/main/docs/roadmap.md#db5i-suspended).
Soaks are waived. CI runs Darwin shader tests in Darling. Run `make test`,
`make lint` and `make bundle` on Apple Silicon and verify AppKit, Metal,
input and audio on hardware. Emulation cannot cover those interfaces.

### Shared Linux client

XTTY and the Tinyland launcher use [the same client library](https://github.com/laputa-systems/tinyland/tree/2a9c49e9a92e0aadd40fa31b7129ae23cb7cb62c/wayland-client-core)
for the backing file, buffer bounds, damage clipping, release, XKB map reads
and repeat timing. XTTY still decides when to render, tracks stale regions,
maps physical keys and handles IME, clipboard, scale and pointer policy.
The application and shared crate use `laputa-rustix` from the fleet registry.
The pinned fleet Wayland bindings and qualification harness use that same
provider. Check both Linux targets with `cargo tree --locked` when updating.
Keep compositor and
seat code out of the client. Run `make test-linux`, `make qualify` and
`make test-crabc` on each architecture after changing the pin.

The engine already uses Ghostty's `src/sound/alsa.zig` for direct PCM.
Tinyland's `alsa-io` handles mixer controls. Laputa's
`packages/laputa-audio/audio.xsh` routes a desktop mix through `alsaloop`.
XSH's fixed-size PCM ioctl descriptors overlap with setup, but do not replace
the terminal's negotiated interleaved writes. Keep one engine playback path
and no mandatory service. Compare negotiation, underrun recovery and mute
on hardware before any replacement.

### Owned Linux qualification

Both native Linux jobs require the owned comparison. Buildlib installs
the [matched Forge release](https://github.com/laputa-systems/forge/releases/tag/release-573da094b364e94164812d646f507bb4339048d9)
from `.github/tools.lock.json`. The Linux archives include both Crabc
profiles. On native Alpine with the locked Zig and Forge packages and rustup's
llvm-tools component, set `FORGE_ROOT` to the extracted Forge directory.
`make build-linux` builds the diagnostic Crabc profile in a fresh
`target/forge` directory. Set `OUT` to another new directory for a repeat.
`FORGE_CRABC_PROFILE=crabc-abort` selects immediate abort.
`make build-musl` remains the production rollback.

After a successful owned comparison, copy either
`.work/qualify-$ARCH/ghostty-rc` or `.work/qualify-$ARCH/xtty-rc` to its own
prefix before running qualification again. Verify with `sha256sum -c SHA256SUMS`
from that prefix. Run `bin/ghostty-rc -e COMMAND` or `bin/xtty-rc COMMAND`.
Each prefix carries its own compiled terminfo. No system install is required.

Use `QUALIFY_OWNED=1 make qualify ARCH=aarch64` or set `ARCH=x86_64`
on the corresponding native Linux host with the locked Buildlib Forge and
Zig installations on PATH. `FORGE_ROOT` and `LINUX_ZIG_ROOT` can name
extracted installations. The Linux Zig executable must run in Alpine.

The harness verifies the installed plugin and both sysroots. It builds
XTTY and the software Ghostty program with immediate abort, using the
engine revision in `engine.lock`. A third candidate builds XTTY with
`FORGE_CRABC_PROFILE=crabc-unwind` and the matching `FORGE_SYSROOT`.
Its link must include Rust panic recovery and Crabc's Rust unwinder.
Printing the version to `/dev/full` must produce a panic message, a
backtrace and status 101. Forge tests recovery and cleanup separately.

The Sway judge compares all three executables with the frozen oracle,
foot and both ordinary builds. It checks executable and link evidence
hashes before and after use. Both XTTY candidates also run the static PIE,
negative link, PTY, headless and Sway tests. The size lines report bytes
as linked and compressed with gzip at level 9. They include differences in
the build profiles and do not isolate the cost of a single library.

For a separate source build or a previously built XTTY executable, use
the following procedure.

The opt-in build for both architectures uses [Crabc](https://github.com/joshuarli/crabc/tree/0b17a4a1e025869a0bcf0f7dce3b596f712d791c/crabc-allocator)
and [Forge](https://github.com/laputa-systems/forge/tree/38795ef49263aa06a09f7d7f7ea99dce982805b6/scripts/linux).
The Rust allocator is static-only. Immediate abort skips panic hooks and
backtraces. The shipped Crabc reference tested by `make test-crabc` still
uses C mimalloc and libunwind. Keep the ordinary musl build as the comparator.

1. In the pinned Crabc image for the native architecture follow the allocator
   README and run `python3 -B crabc-allocator/check_static.py --output .work/aarch64/sysroot`,
   or `.work/x86_64/sysroot`.
   Supply the directory **containing** that sysroot as `CRABC`.
2. Export absolute paths `FORGE` (checkout), `PLUGIN` (matching backend),
   `CRABC`, `FORGE_SYSROOT` (fresh directory), `TARGET` (such as `aarch64-unknown-linux-musl`)
   and `FORGE_TOOLCHAIN=nightly-2026-11-09`. In Forge run
   `scripts/forge-sysroot.sh "$FORGE_SYSROOT" crabc-abort` with rust-src and
   llvm-tools installed. Run its probe on the target.
3. From XTTY run `sh scripts/build-forge.sh target/forge` with an existing
   `target` and a fresh `forge` child. Preserve the build and codegen logs,
   sysroot, engine pin, map, linker trace, object inventory and digests.
   For cross builds transfer `xtty`, `xtty.map`, `xtty.trace`, `xtty.inputs`,
   `xtty.roots` and `xtty.sha256` into the target's `target/forge`.
4. In native Alpine with the Sway test dependencies run `make build-musl`
   then `sh scripts/test-crabc.sh --forge`. The test checks the exact binary
   before and after PTY signal, reference frame, headless and Sway tests.
   It also rejects an injected discarded C allocator.
5. Run `make qualify ARCH=aarch64 FORGE_BUILD=target/forge`. It adds the exact
   executable to the comparison as a fifth terminal and checks its digests
   before and after. `xtty --still` turns off the sound and the screen effect,
   whose animation would make frames depend on the time.

For each architecture two Darwin cross builds produced identical executables.
On native arm64 and native x86-64 each passed the tests in step 4, and agreed
with the oracle, Ghostty and the musl build on all 140 cases and 65 frames.
`judge.rs` lists the allowed differences. The closure holds Rust, the Rust
allocator and the 2 expected Zig engine objects, with no C allocator or
unwinder. The immediate-abort builds passed on both native architectures.
Physical audio and display and longer lifecycle testing remain open.

### Terminal status

State: active, Tier 2 candidate. The Rust → Zig → framebuffer path works on macOS arm64: `xtty --headless OUT.ppm COMMAND...` runs a command in a PTY through Ghostty's full surface and writes the rendered frame. `xtty [COMMAND...]` opens a native AppKit window over the same engine, written in Rust. On static musl Linux it opens a native Wayland window, also written in Rust. Owner direction 2026-12-26: develop XTTY and the subtractive Ghostty fork concurrently under one coordinator. XTTY owns the additive Rust application and the implementation-independent qualification lab. [Ghostty's roadmap](https://github.com/joshuarli/ghostty/blob/main/docs/roadmap.md) owns the subtractive DB campaign. Neither candidate is the production winner yet.

Both windows start in full screen and show the owner's CRT effect. On macOS the engine renders with Metal into its own layer, which the view hosts, and runs the real shader. On Linux it draws on the CPU, and Ghostty's tests compare that effect with the real shader. Evidence: `make engine && make test` builds the Ghostty revision in `engine.lock` and runs the ABI layout check plus one surface test: exact painted pixels, bell, refusal of a second engine, an escape sequence split into single bytes, key input echoed through the PTY, resize, teardown and re-creation, an exact DSR reply read by the child, and the CRT pulse, which redraws only the highlight and stops without focus. `crates/xtty/tests/window.rs` sends synthetic events to the real view and checks the bytes the child receives: text, an arrow, Return, Ctrl+C, Ctrl+/, a committed input method composition whose uncommitted text stays out, and a paste. It also selects a row with the pointer and copies it. It reads the screen and the selection through the accessibility interface. The window was opened on screen once and exited 0 with its child; its on-screen pixels were not captured, because the session lacks the macOS permission. `sh scripts/test-linux.sh aarch64` and `sh scripts/test-linux.sh x86_64` run the tests on static Linux in an Alpine container; both pass, x86_64 under emulation. `crates/xtty/tests/sway.rs` runs the program under headless Sway at 1.5 scale: full screen, typed text, a paste from `wl-copy`, a scale change, leaving full screen, and exit. `crates/xtty/tests/wayland.rs` runs the real window against a small compositor in the same process: fractional and whole scales, resize, both pixel formats, a request for full screen, a replugged keyboard, keys through a keymap that moves Escape to Caps Lock, key repeat, input method text, pointer selection and shape, copy, paste, and the refusal of a paste that could run a command.

`make qualify` compares four terminals under headless Sway in an Alpine container: XTTY, the Ghostty program of the revision in `engine.lock`, the oracle in `oracle.lock`, and foot. `crates/qualify` links no terminal code. It runs in each terminal as the child, sends 140 cases, types on a virtual keyboard with US, German, French and freely numbered keymaps, and compares the replies with values written from the specifications. Both candidates match all of them except one: LF does not return the cursor under LNM, which Ghostty applies to the Return key only. A RIS does not reset LNM either. Both come from upstream and the oracle does the same. The oracle also encodes 19 key cases wrongly, because its Wayland frontend misread the keymap; Ghostty 30f4f4ae58 fixes that. `judge.rs` lists every known difference with its reason, and a listed difference that disappears is a failure too. It also compares 65 frames including a tmux session. The oracle gets `--image-storage-limit=320000000` to match both candidates at Ghostty `569d8ec55`. Direct and split Kitty uploads require replies. At both 1× and 1.5× the judge checks for green pixels from RGB and PNG data and their absence after a truncated upload, even if the candidates agree. It does not cover the mouse, the clipboard or other applications. It passes on aarch64, from a fresh clone too, and on x86_64 under emulation.

Gaps: `make bundle` builds and checks `target/XTTY.app`, but it is signed for the building machine only and has no icon. The Metal layer, the start in full screen and opening the bundle from Finder were not tried on screen. The Linux window has not run on physical hardware or with a sound card; it has no dead keys without an input method and scrolls in wheel steps. A real input method, a real trackpad, VoiceOver, audible sound and layouts other than the test hosts' are untested. Programs cannot read the clipboard. `TERM` is `xterm-ghostty` when a compiled database is installed with the program (`Resources/terminfo` in the bundle; `share/terminfo` beside `bin`, or `/usr/share/terminfo`, on Linux) and `xterm-256color` otherwise. `xtty --terminfo | tic -x -` installs it, because the owner's Alpine installer accepts a single binary. The child exit code is not exposed because macOS reports 0. Linux still uses musl. The owner confirms the right to redistribute the personal font.

`oracle.lock` never changes. When the fork is rebased onto a newer upstream, that rebased tree is compared as well, not instead, so a difference shows whether upstream or a candidate caused it.

Owner decisions, 2026-12-27: the font rights are settled. There is no Linux hardware yet, so CRT latency, audible ALSA sound and a physical display wait for it and block a Linux release only. The macOS check on screen is the owner's, once, at the very end, on the release candidate. XTTY has CI that follows the fleet's rules.

CI (`.github/workflows/ci.yml`) tests and qualifies both Linux architectures on pull requests and pushes. The macOS job runs only when dispatched, because the fleet's rules keep pull requests from waiting for a Mac runner, and it has never run. The main branch requires `gate`. CI publishes no release.

The first XT6 cut landed at `4b2a2ea` with Ghostty `d857147d81`. The host uses the existing Zig UTF-8, base64 and search routines. Comparing `zig ar t` member basenames against `8d6f955aaf` shows ten fewer objects on each target, including simdutf and Highway. `make engine test` passed on macOS. Both Linux test suites passed and the four terminals agreed on all 138 cases on aarch64 and emulated x86_64. Ghostty's Handoff has the throughput numbers.

The engine at `547a08170` uses Zig for Linux glyphs, PNG decoding, mute transport and both former macOS shims. On a fresh build and on cache hits, `scripts/engine.sh` checks that `zig ar t` lists exactly one `ghostty_zcu.o` and one `compiler_rt.o`. This checks the archive layout only. Audit symbols and final linkage separately before claiming C runtime independence. Linux keeps baked effects. Continue XT6, XT7 and XT8 with both candidates, including the base64 and PNG comparisons in [Ghostty's handoff](https://github.com/joshuarli/ghostty/blob/547a08170/docs/roadmap.md). CRT latency still needs a quiet Linux host before release.

The earlier pin `e9008ff8e` introduced the obsolete GTK and cgroup setting diagnostics, Wayland paste confirmation and the faster PNG predictor and RGBA copy. The XTTY Wayland window cancels key repeat on paste. A second request must match the refused text within five seconds and keyboard focus loss clears the prompt.

The standalone `xtty-shader` crate at `32c2cfb` supplies Naga translation to XTTY and Ghostty AppKit. On macOS, Ghostty `1a20e34bc` supplies ABI 7 and the ShaderToy bindings. Windows default to the pretranslated CRT. Run `xtty --shader invert.glsl --headless frame.ppm ls` to capture another effect or omit `--headless frame.ppm` for a window. Put `--shader-animation false|true|always` first for redraws on damage, while focused, or continuously. Captures default to false and windows to true.

Supply one trusted UTF-8 fragment up to 4 MiB defining `void mainImage(out vec4 color, in vec2 position)` without a version directive. The Rust translator uses gfx-rs/wgpu Naga 30.0.2 (MIT or Apache-2.0) with only GLSL input and Metal output enabled, including pp-rs 0.2.1 (BSD-3-Clause). It accepts the Naga GLSL subset with the engine's globals and `iChannel0`. Put helpers before callers. Parse and validation errors include the path. Metal pipeline failure stops the session. Test with `make engine test` and `cargo test --release --locked --workspace`. Inversion matched the legacy Metal path exactly and CRT differed by at most one channel level on the two test sizes. Wider user-shader coverage is still open.

The current engine pin `08d41c701` compiles Black Phosphor and single-window bindings into the engine. Both Linux architectures passed the Crabc PTY, signal, frame and Sway checks in Alpine containers. Neither container exposed an ALSA device.

On native Alpine, `make build-crabc` builds a separate static PIE in `target/crabc/release`. It uses the same Zig archive as `make build-linux`. Set `CRABC_ARCHIVE` to a local copy for offline builds. Both paths check the archive against the architecture-specific SHA-256 in `scripts/build-crabc.sh`. Use the pinned Rust toolchain, GCC, binutils, xz and wget. Rust's LLD supplies the program header layout required by Crabc. GNU ld linked both programs but they exited 127 before main. Remove the panic symbol localization when the published static libc keeps its no_std panic handler private.

Run `make test-crabc` with the Sway dependencies from `scripts/test-container.sh`. It checks ELF hardening, inventories the Crabc link map and verifies executable and evidence digests before and after testing. It rejects foreign archive members, unexpected CRT paths, dynamic imports and non-relative relocations. It then compares the executables, runs a real PTY child with a process-group signal, compares the last frame with musl, and runs the headless and Sway integration tests against the Crabc executable. Keep musl as the default pending physical audio and the owned Linux runtime gate. Inspect `xtty.inputs` alongside `xtty.map` in the release directory. Member names cannot establish source provenance inside LTO objects. Require the Forge compiler and Crabc runtime input traces for release. The Crabc archive includes C mimalloc 3.5.0 and the Rust toolchain supplies libunwind. Both still need qualified Rust replacements for XT6.

## Pinned starting inputs

On native Alpine aarch64 or x86_64 with the pinned toolchain, GCC and binutils, use `make build-musl` for the rollback build. The executable and link map are in `target/release` or the Cargo target directory. Plain Cargo builds on aarch64 select a fixed load address even with position-independent Rust code. The build target gives GCC the pinned Rust musl directory and requests static PIE. It checks the startup objects and runtime archives in the map, requires PIE, RELRO, immediate binding and a non-executable stack and rejects an interpreter, dynamic dependencies or text relocations. Remove the startup override when the pinned compiler selects the correct musl objects itself. This is still a musl qualification build.

`profile.sha256` fixes the font, sound pack, palette, GLSL and pretranslated Metal inputs for both candidates. From the Ghostty checkout at `engine.lock`, run `sha256sum -c /path/to/xtty/profile.sha256`. Fresh builds verify these files before compiling. A changed or missing manifest in the engine cache forces a rebuild. Compare changed assets with the personal files and repeat the frame and audio checks before updating the hashes.

These are source revisions inspected or resolved at planning time, not claims of qualified binaries. Keep them immutable for comparison; lock exact toolchain, SDK, packages and hashes in the executable build manifest. Upgrade inputs only through explicit differential qualification.

| Input | Revision | Purpose |
| --- | --- | --- |
| [joshuarli/ghostty](https://github.com/joshuarli/ghostty/tree/c09e690df98da96f7e0f154df9a0be97caf8afb2) | c09e690df98da96f7e0f154df9a0be97caf8afb2 (tag `oracle/2026-12-26`) | Immutable behavioral oracle, rebased onto upstream 277bf810a. The linked engine is the later revision in `engine.lock` |
| [Ghostty DB roadmap](https://github.com/joshuarli/ghostty/blob/28e63970c3dbc6f9c7bbbb896e0b54fd42a73ea2/docs/roadmap.md) | 28e63970c3dbc6f9c7bbbb896e0b54fd42a73ea2 | Owner-approved product decisions A–J; follow subsequent coordinated roadmap edits |
| [ghostty-org/ghostling](https://github.com/ghostty-org/ghostling/tree/63842bf8e5e481160f81d348da9ff6fd27986798) | 63842bf8e5e481160f81d348da9ff6fd27986798 | Minimal embedding reference only; no Raylib or C frontend |
| [crabc](https://github.com/joshuarli/crabc/tree/d783a6435c41f0878d7556039c93f2fdb12867ba) | d783a6435c41f0878d7556039c93f2fdb12867ba | Linux libc and static PIE CRT candidate for both architectures |
| [forge](https://github.com/laputa-systems/forge/tree/fe6c9994aa55fc1d7bac0d32ac3477ba2a013277) | fe6c9994aa55fc1d7bac0d32ac3477ba2a013277 | Default Rust build/codegen; resolve matching qualified release/toolchain |
| [buildlib](https://github.com/laputa-systems/buildlib/tree/d2cf4d149c76bf0046e13189de9f01abce1b78b3) | d2cf4d149c76bf0046e13189de9f01abce1b78b3 | Fleet build conventions and tool locking |
| [Laputa](https://github.com/laputa-systems/laputa/tree/90bd9474c1e823288e3881fd889b1ce36f5d2086) | 90bd9474c1e823288e3881fd889b1ce36f5d2086 | Existing compositor, packages, guest acceptance |

## Product contract (both candidates)

macOS arm64 and static Linux x86_64/aarch64 only. One native window, one surface, one PTY per process, independent launches allowed. tmux owns multiplexing, persistent history and search. No native retained scrollback or search; preserve correct viewport scrolling/resize/reflow, alternate screen, visible selection, wide cells and bounded image storage. Preserve Ghostty's VT parser, protocol responses, input semantics, Kitty keyboard/mouse/graphics, clipboard safety, Unicode width/graphemes, terminfo, IME, accessibility, scale and fullscreen. Exact embedded personal font only, no fallback/system discovery (deterministic missing glyphs; preserve cell widths/procedural terminal glyphs). Exact personal keyboard press/release, shortcut chimes, bell, mute IPC and audio timing; native CoreAudio on macOS, direct ALSA on Linux. Bake exact personal GLSL effects into CPU kernels on Linux; runtime GLSL on macOS via existing Metal translation. Almost all settings compiled in, with narrow launch, diagnostics, zoom, mute and macOS shader controls. Minimal CLI, direct terminfo export after usr migration. Linux Wayland only, no GTK/X11/DBus/systemd/EGL/Mesa runtime dependencies. Native AppKit on macOS, no Swift/Xcode build dependency in final candidates (Apple SDK/frameworks allowed). Keep actual authorized personal assets; never guess or substitute them. All intentional deviations from baseline must be enumerated with positive and negative fixtures; no unrelated behavior changes.

## Architecture and ownership

Rust application; Zig engine remains Zig. Do not port VT core or independently rewrite renderer, shaping, PTY protocol handling, key encoder or selection. Start at full surface boundary, not raw VT cells: inspect Ghostty src/Surface.zig, App.zig, termio/Termio.zig, termio/stream_handler.zig, apprt/embedded.zig, apprt/wayland/, renderer/Software.zig, renderer/Metal.zig, lib_vt.zig and build graph. Existing embedded runtime is macOS-oriented; do not assume it supports Linux software or that public libghostty-vt includes a complete surface. Extend a private build/runtime seam in the Ghostty fork with a small host adapter, using a separate pinned engine revision; do not copy the whole repository into XTTY or depend on moving main. Keep the immutable oracle separate from both candidate engine revisions. Share tested shader/font/core improvements only through pinned compatible changes; platform implementations remain independently comparable. Preserve MIT notices and donor provenance.

Prescribed initial layout (adjust only for measured implementation constraints): root Rust workspace with xtty-core (host, lifecycle, profile, event types), xtty-bridge (safe wrapper + narrowly scoped unsafe ABI), xtty-wayland, xtty-macos, xtty-audio, xtty binary; qualification/ standalone Rust harness with no linkage to either candidate's engine, fixtures/ sanitized deterministic corpus, oracle adapters as separate child binaries, and docs/roadmap.md. Zig shim source lives in Ghostty fork (private adapter build), XTTY owns Rust wrapper and lock. One coordinator owns workspace/lockfile/build scripts, profile manifest, ABI and shared test contract; leaf writers own disjoint directories. Minimize crates if a module suffices; no elaborate plugin abstraction, async runtime or framework for a single-window program. Prefer blocking/event-driven IO or fleet smol/futures-lite when needed, lexopt if a parser is justified. Reuse existing fleet code after inspecting actual source, not speculative dependencies. Use buildlib and Forge; no new C/C++ source, C shim, Raylib, SDL, GTK or cross-platform UI framework. C-compatible ABI is fine. Final Linux closure: Rust + retained Zig + Crabc, zero C/C++ source compiled or linked into shipped executable, no ambient musl fallback; temporary musl and retained donor C/C++ dependencies must be explicit, measured transition debt, not silently counted as no-C. macOS Apple system libraries allowed; same no-C/C++ source target for app-owned/transitive built code, distinguish platform frameworks. No global unsafe binding spread: explicit length, alignment, lifetime, errors, version/size, thread affinity, cancellation, no unwinding across boundary; allocator/free pairs always owned by allocating side; bounded queues and frame ownership. Use existing Zig renderer damage/export contract (RGBA8 premultiplied sRGB top-down, revision + damage); avoid extra copies if lifetime proven. Metal uses native view/layer, not CPU readback.

## Sequence / parallel lanes

XT0 (ready, shared coordinator + independent QA lane): establish checkouts/worktrees, inspect actual build graph and runtime contracts; pin source/release/toolchain manifest and exact font/shader/audio hashes from owner's config or fork, rights gate. Baseline DB0 and XT0 are one job, not duplicate measurement. Set one shared fixture schema (logical key, physical keycode, modifiers, composition, resize/scale, timestamps, byte chunking, PTY responses, normalized terminal cell/cursor/mode/image state, rendered frame metadata, audio events). Write a standalone executable comparator with seeded synthetic smoke cases and artifact-producing failure reports. Prove oracle against itself (including negative controls that perturb bytes/pixels/keys); oracle uses immutable fork and upstream/reference specs, not shared candidate parser only. Use headless fake PTY and virtual clock; real PTY and compositor tests separately. Pin tolerance and deviations before comparing. Deliver build/test entrypoints in fleet conventions, baseline manifest, first deterministic headless replay and independent failure injection. Start donor/source audits and platform skeletons in parallel using fixture stubs while ABI settles; no waiting for a full benchmark suite to begin useful work.

XT1 (Ghostty private adapter + XTTY bridge, coordinator ABI owner): thin versioned static ABI with opaque engine/session handles; create/destroy, deterministic input/output mode, PTY-backed session, resize/focus/key/text/composition/mouse/clipboard events, action callbacks, frame ownership and damage, audio event hooks and explicit wakeup/shutdown. Derive actual API from existing surface/embedded interfaces; retain tested keyboard encoder, selection, PTY and rendering. For headless use raw byte termio path where available. Do not build two separate core implementations. Keep private export set narrow; compile adapter without UI/GTK. Generate Rust ABI declarations or validate layouts mechanically without requiring a C compiler at runtime; ABI size/offset/version tests and fault injection (invalid inputs, ownership, reentrancy, shutdown). Early end-to-end: Rust feed -> Zig parse -> state + PTY response -> deterministic frame -> comparator. Initial donor pin above; advance only to accepted adapter commit and lock. XT1 acceptance: repeatable headless smoke, exact bytes/cells, deterministic frame, clean teardown and no lifetime failures.

XT2 (headless Rust host, depends on XT1 stub then real ABI): state/lifecycle/config, command launch, event loop, bounded queues, terminal response and close/quit semantics; bridge to existing Zig PTY with fake backend for replay. No duplicate VT logic. Accept randomized chunking, events and resize with oracle exactness, sustained output with no history growth and resource/lifetime checks.

XT3 (Linux platform, independent after event/ABI stub): direct native Wayland client, xdg-shell, seat/keyboard repeat, keymap/compose, clipboard, text-input-v3, scaling, wl_shm frame callbacks and buffer release/damage, compositor disconnect. Reuse Ghostty fake compositor and VM protocol cases; reuse fleet Wayland code if client-side semantics fit; otherwise use pinned pure Rust wayland-backend/client in Rust mode, not libwayland-client C backend. Native keymap handling is a correctness risk: qualify pure Rust implementation against xkbcommon oracle, not a US-only mapping. QEMU x86_64 and aarch64 plus real hardware. Acceptance: physical inputs through PTY and pixels, IME, clipboard and hostile compositor/lifetime cases, no X11 or GTK; static ELF gates at release.

XT4 (macOS platform, independent after event/ABI stub): Rust AppKit via pinned objc2 bindings or existing fleet native binding if equivalent; minimal NSApplication/NSWindow/NSView, actual Metal surface, key/text/IME NSTextInputClient, accessibility, pasteboard, resize/scale, fullscreen, focus, minimal menu, run-loop/main-thread correctness. Existing Swift app is behavioral reference; pure Zig subtractive DB2 independently implements same contracts. Native arm64 test hardware, no Swift/Xcode build invocation; package .app with proper SDK, framework linking, plist/signing. Accept real native event injection, VoiceOver/IME smoke, Metal/GLSL pixels, repeated teardown and signing/launch.

XT5 (audio and profile/assets, independent after XT0): Rust audio synthesis and mute transport port from the fork’s `src/sound/`. Compare with `src/sound/control.zig` tests and the immutable oracle’s `test/sound-mute/run.sh`. Match PCM/waveforms, volume, generation-based mute, peer credentials, deadlines and hostile endpoints, no real-time allocation/locks/IPC. ALSA direct ioctls through Crabc facade or qualified static musl transition; CoreAudio via Rust FFI. Coordinate DB3/DB4/DB5F for single exact asset manifest, no duplicate shader port or font pipeline; retain Zig renderer/font code initially. Verify hash/glyph/CRT frames and audio; no proprietary assets or captured private sessions committed without rights.

XT6 (static Rust allocator qualified, diagnostic terminal adoption open): inventory all compiled objects, build scripts and dependency sources including hidden C/C++ through Zig packages, xkbcommon, font/shaping, SIMD, image decoding, shader translation, libc and sound. Start with explicit static musl transition only if needed; compare Crabc pin vs new qualified snapshot, use exactly one CRT/libc/allocator contract across Rust/Zig; no duplicate allocator ownership or mixed sysroots. Native Crabc release is gated by needed symbols/layout/syscalls/TLS/threading/PTY/signals/ALSA correctness on both arches. For retained C dependencies choose pure Rust/Zig donor only after capability audit; first qualify no-discovery embedded font raster/shaping via pure implementation (e.g. skrifa/Swash/rustybuzz as appropriate), pure Rust PNG decoder against Kitty corpus, pure Zig/Rust SIMD path, and macOS GLSL translation closure (hardest: glslang/SPIRV-Cross replacement or proven equivalent). Keep exact current behavior; no arbitrary GLSL removal on macOS. Document specific donors, licenses, pinned revisions and corpus before implementation; use native software kernels on Linux, not runtime GL. No forced speculative rewrite of core. Record any unresolved C/C++ blockers and keep candidate non-production until final contract met. Gate by source/object/link map audit, no PT_INTERP/DT_NEEDED, PIE/hardening, reproducible builds; distinguish host toolchain code from shipped code. Forge default; upstream rustc/LLVM as qualification oracle, not a hidden release fallback.

XT7 (qualification lab, begins with XT0 and runs throughout; independent owner): maintain three-way comparator (immutable baseline, subtractive candidate, additive candidate), each as separate process; tests must not link candidate engine into the comparator. Exact state/response equality except explicit spec deviations, pixel comparison with fixed per-backend tolerances and negative controls, audio sample equivalence and event timing, real key sequences (physical/unshifted/consumed modifiers, repeat/release, compose, IME), PTY signals/backpressure/child reaping, terminal escape fuzz and split chunks, selection/clipboard trust boundaries, Kitty image clipping/eviction, long-run memory, resize storm, compositor disconnect, clean teardown. Import relevant existing Ghostty tests, fake Wayland, QEMU, renderer/reference tests and independent terminal protocol fixtures (vttest and pinned tmux tests where applicable). Capture only synthetic or explicitly sanitized/authorized sessions; no shell secrets, private logs, clipboard or auth data. Cover actual tmux, ish/XSH, Vim, SSH to test endpoint, fleet agent TUIs, tmux copy/search mode and missing glyph contract; do not depend on owner manually discovering defects. Native platform smoke is non-negotiable; untested environments are blocked, not passed. Fuzz with deterministic seeds and minimize/save every real divergence. Re-run past counterexamples on every change. Require zero unexplained deterministic diffs, zero known P0/P1 correctness/security bugs, no unexplained skips in required coverage, and bounded resource use through repeated resize and exit; record actual results. Add protocol-specific assertions independent of shared engine to avoid common-mode false confidence.

XT8 (paired hillclimb and release qualification, after feature parity, continuously measure earlier): compare current immutable oracle, DB candidate and XT candidate at equivalent feature/asset/profile settings; record feature deviation ledger and compare no-history baseline where appropriate. Measure first-party production LOC, donor/adapter/transitive source and C/C++ LOC separately, executable/bundle/compressed bytes, static vs dynamic closure, build deps/toolchain, clean/warm/incremental times, idle RSS/PSS/CPU, startup-to-first-frame, p50/p95/p99 input-to-frame, scroll throughput, 1080p/4K animated shader CPU, long-run growth and engine upgrade effort. Benchmark on isolated native hosts; same workload/hardware/config, repeat and report variance, no concurrent build contention. No material regressions versus matched qualified baseline (>5% median / >10% p95 outside noise), no idle regression with shader off; tune only measured bottlenecks, fix correctness first. DB's size targets remain goals, not measured claims. Keep release candidate tags outside usr automatic release- discovery; don't change Laputa/usr pins or replace production executable without explicit release authority and rollback proof. Qualify package closure/terminfo/installation and old CPU opt-in policy. Winner selected by evidence, not language loyalty; maintain both until qualified comparison and owner decision. Tier 2 until adoption decision.

## Coordinator operating rules

One owner of both campaigns, one writer per file/interface, existing usr orchestrate/worktree/worker skills, cheap parallel workers first and frontier escalation for genuinely hard adapter/compiler/graphics work. No bespoke queues/heartbeat/status files, no broad refactors, no serialized handoffs that can be stubbed, no duplicated benchmark jobs. One source of truth for shared qualification/profile/metrics here; Ghostty roadmap records DB-specific state and links exact shared results. Update Status and Sequence in place with accepted commits, actual commands/results/skips, active blockers and next ready slices; Git history is progress log. Small tested commits; integrate only after narrow gates, full cross-target suite at milestones. Respect current repository push/PR/release permissions; no force pushes, destructive history changes, external consumer mutations or production adoption without authority. If environment or dependency fails, park only blocked slice, pursue other work, report exact blocker/reproduction and retry condition. Do not claim parity, no-C, Crabc or completed functionality without proof. Resume by reading both roadmaps and checking actual commits, worktrees and CI; do implementation, not another planning pass.
