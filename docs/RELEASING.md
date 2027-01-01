# Releasing chibipop

## What a release is

Two assets, one per platform. A Windows-only release carries the zip alone.
See [A Windows-only release](#a-windows-only-release).

```
chibipop-vX.Y.Z-windows-x64.zip
chibipop-vX.Y.Z-linux-x64.tar.gz
```

**The Linux asset starts at v0.9.9.** Every release up to and including
v0.9.3 carried the zip alone.

**Both names are a forever contract.** Every shipped binary's update check
parses asset names off `releases/latest`
([`ARCHITECTURE.md`](../ARCHITECTURE.md#packaging-and-ci)), so the
`chibipop-v` prefix and the `-windows-x64.zip` / `-linux-x64.tar.gz` suffixes
cannot change shape — not even to look tidier. `scripts/package-linux.sh`
refuses a version that would not produce a parseable name.

The zip contains:

```
chibipop-vX.Y.Z-windows-x64/
  chibipop.exe                 the application
  README.md
  LICENSE
  plugins/meikiocr/plugin.toml
  plugins/meikiocr/adapter.py
  plugins/meikiocr/config.toml
  plugins/little-ocr/          little-ocr.exe, plugin.toml, config.toml, README.md
    models/                    the little-ocr models, pinned (see below)
  plugins/little-ocr-mini/     little-ocr-mini.exe, plugin.toml, config.toml
    models/                    the little-ocr-mini model, pinned (see below)
  plugins/weipomu-ocr/         the weipomu-ocr engine and models, ~26 MiB
    weipomu-ocr.exe
    model.bin  detector.bin  names.bin  lm.bin
    plugin.toml
    SHA256SUMS.txt
    README.md
    LICENSE.md                 not GPL; shipping the engine without this
                               would be a licence violation
```

Both binaries embed the default deconjugation rules. Neither release asset needs an external rules file.

**The dictionary database is deliberately not in it.** It is 232 MiB, and it
is built from dictionaries we have no right to redistribute — 大辞林 is
commercial. The user supplies their own Yomitan archives and runs the builder
once. That is the one step a downloaded binary cannot remove.

`chibipop.toml` is not shipped either: it is written with defaults beside the
executable on first run.

**`plugins/meikiocr/` ships enabled by discovery.** It is the reference
text-provider plugin. Discovery adds it to the in-memory
enabled list when its manifest parses successfully. `config.toml` holds the
machine-specific meikiocr install path, the HF cache directory, and the ONNX
thread cap — the user edits that file, never `adapter.py` or `plugin.toml`.

**`plugins/weipomu-ocr/` is a prebuilt third-party engine.** Its author supplies
the whole folder. Never edit a file in it. To update the engine, replace the
folder and check it with `sha256sum -c SHA256SUMS.txt`.

### The little-ocr pin

The zip carries the models of one little-ocr release. The Windows job
downloads the release that `LITTLE_OCR_TAG` names in
`.github/workflows/release.yml`. It does not take the latest release.
The latest release can carry a detector that regresses chibipop. The
`det_v5` detector in little-ocr v1.5.1 scored 70.67% on kanken (v1.3:
91.59%) and 30% stress CER (v1.3: 6%).

The job checks the zip against `SHA256SUMS.txt`. It unzips the models
and checks every file that the sums file lists. It then checks
`det_q8.ldet` against `LITTLE_OCR_DET_SHA256`, the pinned detector
hash. A mismatch fails the job before any asset exists.

To move the pin:

1. Benchmark the new little-ocr bundle in chibipop.
2. Change `LITTLE_OCR_TAG` and `LITTLE_OCR_DET_SHA256` in one commit.
3. Update the model footprint in [`BENCHMARKS.md`](BENCHMARKS.md).

### The little-ocr-mini pin

The zip carries one `.lmin` model from one little-ocr-mini release. The Windows
job downloads the model that `LITTLE_OCR_MINI_TAG` and `LITTLE_OCR_MINI_MODEL`
name in `.github/workflows/release.yml`. It does not take the latest release.

The job checks the model file against `SHA256SUMS.txt` from the same release.
It then checks the file against `LITTLE_OCR_MINI_SHA256`. A mismatch fails the
job before any asset exists.

To move the pin:

1. Benchmark the new `.lmin` model in chibipop.
2. Change `LITTLE_OCR_MINI_TAG`, `LITTLE_OCR_MINI_MODEL`, and
   `LITTLE_OCR_MINI_SHA256` in one commit.
3. Update the benchmark table in [`BENCHMARKS.md`](BENCHMARKS.md).

### The Linux tarball

Same shape, plus what a Wayland install needs. One `tar xzf` is the whole
installation:

```
chibipop-vX.Y.Z-linux-x64/
  chibipop                     the application
  README.md
  LICENSE
  models/meiki/                the OCR engine's three ONNX models, ~46 MiB
    meiki.text.detect.v0.1.960x544.onnx
    meiki.text.rec.v0.960x32.onnx
    meiki.text.rec.v0.vertical.32x480.onnx
    SHA256SUMS.txt
    LICENSE.md                 the weights are LGPL-3.0; shipping them
                               without this would be a licence violation
  extras/                      session integration for setups the settings
    README.md                  window's Autostart checkbox does not cover
    chibipop.desktop
    chibipop.service
    hyprland.conf
```

`models/meiki` sits beside the binary because that is the first place
`models::locate()` looks, and the layout is not folklore:
`crates/chibipop-linux/tests/tarball_layout.rs` builds the real asset,
extracts it, and asks the binary's own search where the models are. The
digests are verified twice — once by `scripts/package-linux.sh` as it stages
them (a mismatch fails the release) and once by the binary when the OCR
engine opens (a mismatch refuses the engine rather than recognising with
something else).

**The tarball works with no network and no first-run download.** There is no
`libonnxruntime.so` in it and no rpath: on linux-x64 `ort`'s pinned
`download-binaries` prebuilt is a *static* archive, so ONNX Runtime is inside
`chibipop` (which is why the binary is ~62 MB). The original design expected a
shared library beside the binary. A 2026-08-26 check found the prebuilt
statically linked instead. `ldd` on the shipped binary names the entire floor:

```
libstdc++.so.6  libgcc_s.so.1  libm.so.6  libc.so.6
```

so a user needs glibc, libstdc++ and a Japanese font, and nothing else.

**Runner floor: `ubuntu-24.04`, deliberately not `ubuntu-latest`.** The
Wayland/tray/OCR stack is pure Rust over a statically linked ONNX Runtime, so
the image's glibc and libstdc++ are the only floor this binary imposes on a
user's distro — build on the newest image and every image migration silently
drops older distros.

The pin is not simply "the oldest image GitHub hosts", because that image
cannot build this crate. `ubuntu-22.04` is still hosted and still schedules;
it was tried, on this workflow, and the link fails: `ort`'s pinned prebuilt
ONNX Runtime is a static archive compiled against a newer toolchain, so it
needs `__isoc23_strtoull` and friends (glibc 2.38 — 22.04 has 2.35) and
`_M_replace_cold` (libstdc++ from GCC 13 — 22.04 has 12). **The prebuilt sets
the floor, not the runner catalogue**, and `ubuntu-24.04` is the oldest hosted
image that satisfies it. Moving the pin forward when 24.04 retires is a
deliberate bump of the supported-distro floor, made in a commit that says so.
The runner pin and the `ort` linkage are coupled, so re-verify the runner
floor on every `ort` bump.

The release run prints the real numbers rather than a distro name — the
highest versioned symbol the binary references from each library — so
"does chibipop run on my machine" has an answer that does not require
guessing:

```
objdump -T target/release/chibipop | grep -oE 'GLIBC_2\.[0-9]+'    | sort -uV | tail -1
objdump -T target/release/chibipop | grep -oE 'GLIBCXX_3\.4\.[0-9]+' | sort -uV | tail -1
```

**Measured on the v0.9.9 run: `GLIBC_2.39` and `GLIBCXX_3.4.31`**, over
`libstdc++.so.6`, `libgcc_s.so.1`, `libm.so.6` and `libc.so.6`. No
`libonnxruntime.so`, as designed. Quote those two numbers when someone asks
whether the tarball runs on their distro; a distro older than either needs the
source AUR package or a source build. Re-read them from each release run —
they move when the runner pin does.

(`ci.yml`'s Linux *gate* is pinned separately and for a different reason — it
only has to compile and test, not define anyone's floor.)

The tarball is reproducible: sorted entries, no owners, one timestamp (the
commit's), `gzip -n`. Repackaging the same commit twice gives the same bytes,
so "is this the asset the workflow built" is a `sha256sum`.

### The AUR packages

Two, templated in [`packaging/aur/`](../packaging/aur) and pushed by hand. An
Arch user installs and updates through pacman and never sees a tarball:

| package | builds from | ONNX Runtime |
|---|---|---|
| `chibipop-bin` | the release tarball above | inside the binary — nothing to install |
| `chibipop` | the release **tag** | the distro's `onnxruntime`, dlopened |

`chibipop-bin` compiles nothing: it repacks the asset. The one flag that
makes the source package a *distro* package is `--no-default-features
--features system-onnxruntime` — the default feature downloads a pinned
ONNX Runtime prebuilt mid-build and links it statically, which a distro
package must not do, and `system-onnxruntime` switches `ort` to dlopening
`libonnxruntime.so` instead. Nothing else about the build differs, and the
models are committed, so neither package downloads anything but its own
source.

Both install one layout, and it is not free-form: `/usr/bin/chibipop`
resolves its models by walking up from its own directory
(`models::LAYOUTS`).

```
/usr/bin/chibipop
/usr/share/chibipop/models/meiki/                    the three ONNX models
/usr/share/applications/chibipop.desktop
/usr/lib/systemd/user/chibipop.service               a *user* unit
/usr/share/icons/hicolor/scalable/apps/chibipop.svg  the .desktop entry's Icon=
/usr/share/doc/chibipop/{README.md,extras/}          snippets, not config
/usr/share/licenses/<pkgname>/{LICENSE,LICENSE.models.md}

```

Move `models/meiki` or its digest files, and the package still installs.
The binary then refuses to start OCR.
`crates/chibipop-linux/tests/aur_packaging.rs` runs each PKGBUILD's own
`package()` over a stub `$srcdir` and asks the binary's model search where
the models are in the `$pkgdir` that comes out. It needs no `makepkg`
(`package()` is a shell function over `install`), so it runs on a CI runner
like any other test.

A pacman install is never portable mode: nothing writes a `chibipop.toml`
beside `/usr/bin/chibipop`, so config, data and state land in the XDG
directories.

**Bumping.** One command rewrites both templates for a tag — pkgver, pkgrel,
every checksum, and both `.SRCINFO`s:

```bash
packaging/aur/bump.sh v0.9.0
```

It downloads exactly the sources the PKGBUILDs declare *after* the version
rewrite, so a URL a new tag breaks fails there instead of on a user's
machine. `--local FILE` supplies one source from disk instead (matched by the
name the PKGBUILD gives it), which is how the packages are rehearsed before a
release exists; `--only NAME` does one package; `--no-srcinfo` skips the
`.SRCINFO` regeneration for a box with no `makepkg`. Then review the diff and
push each package by hand — the script prints the three commands.

**Rehearsing in a clean container.** No tag and no release asset needed:
build the tarball locally, point a copy of the PKGBUILD at it, and let
`makepkg -s` resolve the declared dependencies for real.

```bash
docker run --rm --cap-add SYS_NICE -v /tmp/aur:/host:ro archlinux:base-devel bash -c '
  pacman -Syu --noconfirm --needed sudo namcap sway
  useradd -m builder && echo "builder ALL=(ALL) NOPASSWD: ALL" >/etc/sudoers.d/builder
  cp -r /host/pkg /home/builder/pkg && chown -R builder /home/builder/pkg
  su - builder -c "cd ~/pkg && makepkg -s --noconfirm" && namcap /home/builder/pkg/*.pkg.tar.zst
  pacman -U --noconfirm /home/builder/pkg/*.pkg.tar.zst && chibipop --version'
```

`--cap-add SYS_NICE` is only for the last step worth doing: Arch's `sway`
carries `cap_sys_nice=ep` and a container without that capability cannot
`execve` it at all. With it, `WLR_BACKENDS=headless WLR_RENDERER=pixman sway`
gives the *installed* binary a real compositor, and `chibipop run` must log
`worker: pipeline up` — which is the OCR engine resolving
`/usr/share/chibipop/models/meiki` and digesting all three models, and on the
source package also the system `libonnxruntime.so` being found.

`namcap` must report **no errors**. The warnings it does report are these,
and all of them are accepted:

- `ELF file is unstripped` (`chibipop-bin` only) — deliberate, exactly as the
  tarball ships it. The source package takes makepkg's default and is
  stripped.
- `Unused shared library ld-linux-x86-64.so.2` — the loader.
- `Dependency libgcc / libstdc++ detected and implicitly satisfied`, and
  `Dependency included, but may not be needed ('gcc-libs')` — naming
  `gcc-libs` for a `libgcc_s`/`libstdc++` user is Arch convention, and
  namcap's heuristic disagrees with it, not with us.
- `Dependency included, but may not be needed ('onnxruntime')` (source
  package only) — it is dlopened, so nothing namcap can read links to it.
  Dropping it would ship a package whose OCR dies on first use.

An error namcap *did* report and that was fixed rather than accepted:
`Dependency hicolor-icon-theme detected and not included`. Both packages
install an icon into that theme's directories, so both depend on it.

## Cutting one

1. **Decide the version.** Update `version` in `Cargo.toml`.
2. **Run the automated gate locally** — [`REGRESSION.md`](REGRESSION.md). Do not tag a
   commit you have not gated.

> [!warning] **v0.7.2 is deliberately never tagged. Do not tag it later.**
> Its headline feature was the rebuild-and-promote path — stage a
> `chibipop.sqlite.new`, stop and `join()` the worker, rename, respawn — and
> that path **deadlocks**: the worker's closure completed, `join()` never
> returned, and the main thread stopped pumping the messages its low-level
> input hooks are serviced from. Windows then serialises every mouse move and
> keystroke on the machine behind it. It froze the user's whole desktop twice.
> v0.7.2 is merged (`036e4fd`) and is the base v0.8.0 was built on, so its
> history is not going anywhere — but there is no build of it anyone should
> run, and a tag would invite one. **v0.8.0 deletes that path**, which is what
> makes the deadlock unreachable; see [`BACKLOG.md`](BACKLOG.md) §24.
>
> The release workflow would refuse a `v0.7.2` tag anyway — `Cargo.toml`
> is past that version, and the workflow checks the match.
3. **Commit** the version bump.
4. **Tag and push:**
   ```bash
   git tag v0.1.0
   git push origin main --tags
   ```
5. The **Release** workflow builds both assets and creates one **draft**
   release carrying both. The tag/`Cargo.toml` check runs first, on its own
   tiny job, so a mismatched tag costs no build runners; the draft is created
   last, from artifacts, so a release never exists with only half its assets.
6. **Open the draft, unpack both assets somewhere clean, and run them.**
   - Windows: unzip, `chibipop.exe run` starts.
   - Linux (skip for a Windows-only release): `tar xzf`, then
     `./chibipop probe` and `./chibipop run` — the log must say `worker: pipeline up`, which is the OCR engine finding and
     digesting `models/meiki` beside the binary. Then publish.
7. **Bump the AUR packages** once the release is published — the source URLs
   point at it. Skip this step for a Windows-only release:
   ```bash
   packaging/aur/bump.sh vX.Y.Z
   ```
   Build both in a clean container (recipe above), then push each by hand.
   `chibipop-bin` is the one an Arch user gets in seconds; the source package
   is the one that works on a distro whose glibc the tarball is too new for.
8. **Refresh the latest-build copy** so `Documents\chibipop-latest` runs the
   version you just shipped. It is a manual PowerShell copy — the
   `scripts/blank-copy.ps1` this step named until 2026-08-29 does not exist,
   in this repository or anywhere on the machine. The commands, and the list
   of files that must never be touched, are in
   [`REFERENCE.md`](REFERENCE.md#the-latest-build-copy).

Step 6 is not ceremony. Nothing in CI can hover over Japanese text, so the
first real exercise of a release build is a human doing it.

**Rehearsing the packaging without a tag.** A tag is permanent and a draft is
awkward to unpublish, so the Release workflow also takes a
`workflow_dispatch` on any branch: it runs the same jobs and the same script,
uploads both assets as workflow artifacts, and creates nothing. Locally, the
Linux half is one command — no workflow needed:

```bash
cargo build --release --workspace --exclude chibipop-windows
scripts/package-linux.sh v0.8.2        # -> dist/chibipop-v0.8.2-linux-x64.tar.gz
```

## A Windows-only release

The Release workflow has no Windows-only switch. It always builds both assets.
The Linux job must pass, or no draft exists. v0.9.15 was the first
Windows-only release.

1. Do steps 1 to 4 of "Cutting one". The workflow then makes the draft.
2. In the draft, delete `chibipop-vX.Y.Z-linux-x64.tar.gz`.
3. Set the title to `chibipop vX.Y.Z (Windows only)`.
4. In the notes, state that Linux stays on the earlier version.
5. Unpack the zip, run it, and publish. Skip the Linux check in step 6.
6. Skip `packaging/aur/bump.sh`. The `chibipop-bin` source URL names a tarball that does not exist.

**Never suffix the tag.** Use plain `vX.Y.Z`, not `v0.9.15-win`.

- `is_newer` parses three dot-separated numbers. A suffix makes every shipped binary report no update.
- The workflow forces the tag to equal the `Cargo.toml` version. With a suffix, the new binary cannot parse its own version.
  It then never sees a later release.

**Never mark the release as a prerelease.** The update check reads `releases/latest`. That endpoint skips a prerelease, so Windows users get no update.

**The effect on Linux.** `releases/latest` is per repository, so the Linux update button reports the new version. It shows this text:

> vX.Y.Z is available, but that release carries no linux-x64 tarball. Update with your package manager, or see github.com/stellarie/chibipop/releases.

`News.asset` is optional, so this is a valid report and not an error. The "package manager" hint is false for this release, because the AUR stays on the earlier version. The release notes must say so.

## What CI enforces

`.github/workflows/ci.yml` runs the [`REGRESSION.md`](REGRESSION.md) automated gate on
every push to `main` and every pull request. The Linux CI gate is temporarily disabled
(`if: false`) until Linux UI parity is updated. Both bins are named `chibipop`, so
link-producing steps exclude the foreign bin crate (see the workspace `Cargo.toml`):

- Frontend checks in `crates/chibipop-windows/ui/`: `pnpm install --frozen-lockfile`,
  `pnpm check`, `pnpm build`, and verification that `dist/index.html` and `dist/popup.html` exist.
- `cargo test --workspace --exclude chibipop-linux` **three times** — the
  wheel accumulator's process-global
  statics produced an intermittent red once that a single run missed.
  This Windows sweep has no count ceiling. The Linux sweep must stay at or
  below the **ceiling** of 360. See item 42 in `docs/BACKLOG.md`.
- Clippy, asserting the accepted-error **count is exactly 1**. The repo
  carries one accepted error on purpose, so `-D warnings` always exits
  non-zero; a second is the regression to catch, and an exit code cannot see
  the difference. (It was 4 until 2026-08-09, when the hot-reload branch
  deleted the loop that produced one of them, 3 until 2026-08-25, when the
  layout walk moved into core, and 2 until 2026-08-26, when the upstream
  v0.9.x merge rewrote `deconj.rs` past its `useless_conversion` — that
  merge's own three new `src/worker.rs` findings were refactored away, not
  accepted. This number moves; when it does, `REGRESSION.md`'s gate table
  and `ci.yml` move with it, in the same commit.)
- Clippy again with those suppressed, asserting **zero** other findings.
- `cargo build --release --workspace --exclude chibipop-linux`.

`.github/workflows/release.yml` runs a subset of the same gates on the tag
itself — tests on both platforms, plus the OCR quality gate on the Linux job —
and refuses to build at all if the tag disagrees with `Cargo.toml`. It is not
a second CI: pushing a tag on a commit CI has not already gated is the mistake
it cannot save you from.

### What CI cannot do

Everything in the `REGRESSION.md` manual tests — anything needing real pixels or
a real hand on the mouse. A GitHub runner has no Japanese OCR recognizer and
no screen, so `tests/golden.rs` and `tests/ocr_fixture.rs` **self-skip** there
rather than fail. A self-skipped test still counts as a pass under the ceiling.

**That is a trade, not a free win, and it is worth naming.** A self-skip is an
early `return`, and a `#[test]` that returns is a pass — so the totals in
`REGRESSION.md` include tests that asserted nothing, in CI *and* in any local
tree without a built database. `golden_corpus` is the one that matters: it is
the only check of real deconjugation against a real dictionary, and it is
silently the one that never runs. See [`BACKLOG.md`](BACKLOG.md) §27.

That means a green CI badge means "the pure logic is sound and it compiles",
not "the popup works". The manual tests are still a human, every time.

## If the icon or manifest changes

`crates/chibipop-windows/assets/chibipop.res` is committed rather than
compiled, so no build depends
on locating a Windows SDK. Regenerate it from **PowerShell** — MSYS2 mangles
`rc.exe`'s `/flag` arguments under git-bash:

```powershell
$rc = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter rc.exe |
      Where-Object { $_.FullName -like "*x64*" } | Select-Object -Last 1
Push-Location crates/chibipop-windows/assets
& $rc.FullName /nologo /fo chibipop.res chibipop.rc
Pop-Location
```

## Open decisions

- **The package is self-contained.** `chibipop build-dict` is in the binary
  and the settings window drives it, so a download needs no toolchain at all.
  The Python builder was deleted on 2026-07-31, once the Rust one had been
  verified byte-identical on the real archives and a fresh install had been
  driven end to end.
