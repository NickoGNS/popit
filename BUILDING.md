# Building Popit

Prerequisites and the build command are in the [README](README.md#install).

## Checks

CI runs these on pushes to `main` and on pull requests:

```
cargo deny check
cargo fmt --check
cargo clippy --release --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```

## Releases

Releases are built by `.github/workflows/release.yml` when a `vX.Y.Z` tag (the version in `Cargo.toml`) is pushed; a tag with a dash (`vX.Y.Z-beta.1`) is a pre-release. Only that build has the updater switched on (`POPIT_UPDATE=1`).

## Icon

The exe icon is `assets/icon.ico`, built from `assets/icon.svg` with ImageMagick:

```
magick -background none -density 1536 assets/icon.svg -define icon:auto-resize=256,64,48,32,24,16 assets/icon.ico
```
