# libopus 1.5.2

From the official release, https://downloads.xiph.org/releases/opus/opus-1.5.2.tar.gz
(SHA-256 `65c1d2f78b9f2fb20082c38cbe47c951ad5839345876e46941612ee87f9a7ce1`, as in the
release's SHA256SUMS.txt). BSD-3-Clause: see `COPYING`.

Only what `build.rs` compiles is kept, unchanged: `include/`, `src/`, `celt/` and `silk/`
with `silk/float/`, and the source lists `*_sources.mk`. Left out: the demos, the tests,
the fixed-point code, the SIMD code for x86, ARM and MIPS, and `dnn/` (DRED, deep PLC).
