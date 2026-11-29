# Scoper portable core review

This repository contains the Stage 1 validation baseline for extracting Scoper from the Neovim configuration. The working plugin is in [the pinned reference checkout](https://github.com/abhi-k9/nvim-config/tree/f08e94ad5bdea6c0bf70db1ff043f2c440eb9b32/scoper.nvim). Install the plugin from there during review.

## Reproduce the baseline

Use Python 3.9+, Git, Neovim 0.12.6 and ripgrep. Run from this repository. The checkout commands require network access. An existing clean checkout at the same revision works offline.

```sh
git clone https://github.com/abhi-k9/nvim-config.git reference
git -C reference checkout --detach f08e94ad5bdea6c0bf70db1ff043f2c440eb9b32
python validation/baseline.py reference --runs 25
```

The driver checks the Git revision and plugin working tree, creates temporary stores and caches, generates two C++ builds and compares the filtered databases to an independently constructed expected sequence. It verifies both source files byte-for-byte, both command representations, arguments with spaces, response files, duplicate translation units, cache reuse, captured scope lifetime, build selection, toggle and reload. Each sample starts a fresh editor. Concurrent runs share cache storage across real editor and worker processes. `--strict` additionally requires a single output digest and zero cold directory-creation failures. Unexpected errors and incorrect outputs always fail. The larger timing run and its raw samples are in [linux-baseline.json](validation/linux-baseline.json).

Run the existing plugin suite from the source checkout's `scoper.nvim` directory with `nvim --headless --noplugin -u NONE -l tests/run.lua`. From the checkout root, run `nvim --headless --noplugin -u NONE -l scoper.nvim/tests/run.lua tests/scoper_telescope_spec.lua` for real host integration. Substitute `tests/scoper_explorer_spec.lua` for explorer behavior. The reference suite normally fetches Plenary on the first run. The workflow preseeds the observed revision. Host tests additionally need the plugins from the reference lockfile, or the host's documented offline seed.

The GitHub Actions matrix runs the reference suite and a smaller generated fixture on Linux, macOS and Windows. Wall-clock thresholds belong on matched machines. The matrix checks correctness.
