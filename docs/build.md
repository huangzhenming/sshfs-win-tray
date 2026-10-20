# Building

Only Docker is needed. Neither Windows nor the build machine needs Rust or mingw.

## 1. Build

```bash
./build.sh
```

The first run builds the `sshfs-win-tray-build` image from the repo's `Dockerfile`; then the
unit tests run and the exe is built inside the container.
Output: `target/x86_64-pc-windows-gnu/release/sshfs-win-tray.exe`.

## 2. Checks (same as CI)

```bash
./build.sh cargo fmt --check
./build.sh cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings
./build.sh sh ci/check-imports.sh
```

`ci/check-imports.sh` verifies that the exe imports only DLLs that ship with Windows (the
allowlist is in the script).

## 3. Version

The version comes only from the git tag (the version in `Cargo.toml` is a placeholder).
`build.rs` runs `git describe --tags --always --dirty` at build time; the result is shown in
About and in the debug log:

| State | Version |
|---|---|
| exactly on tag `v1.2.0` | `1.2.0` |
| 3 commits after the tag | `1.2.0-3-gabc1234` |
| uncommitted changes | `-dirty` appended |

## 4. CI

Every push to any branch and every PR runs `.github/workflows/ci.yml`: the build and checks
above, a smoke test that starts the exe on Windows Server 2022/2025, and an upload of the
`sshfs-win-tray-<version>` artifact.

## 5. Release

```bash
git tag v1.2.0
git push origin v1.2.0
```

The tag must look like `vMAJOR.MINOR.PATCH`. Once CI passes, a GitHub Release is created with
`sshfs-win-tray.exe` and its `.sha256`.
