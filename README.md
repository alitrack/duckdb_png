# duckdb_png

Write SQL pixels as PNG or animated PNG from DuckDB. The same Rust extension runs on Linux x86-64 and DuckDB-Wasm EH. This is a local, unsigned build using the v1.5.6 C extension API. Only load unsigned extensions you trust.

## Quick start

With Rust (tested with 1.100.1), Cargo, Bash and DuckDB CLI v2.0.1, run `bash build.sh`, then start `duckdb -unsigned` from this folder.

```sql
LOAD './target/png.duckdb_extension';
COPY (SELECT x,y,x,y,128 FROM range(256) a(x) CROSS JOIN range(256) b(y))
TO 'gradient.png' (FORMAT PNG, WIDTH 256, HEIGHT 256);

SELECT png_agg(x,y,x,y,128,256,256) AS image
FROM range(256) a(x) CROSS JOIN range(256) b(y);

SET threads=1;
COPY (SELECT t,t,0,255,160,50 FROM range(64) a(t) ORDER BY t)
TO 'moving.png' (FORMAT PNG, WIDTH 64, HEIGHT 1, FRAMES 64, FRAME_MS 80, LOOP 0);
```

## Contract

- COPY takes integer columns by position. Use `(x,y,gray)`, `(x,y,r,g,b)` or `(x,y,r,g,b,a)`. The origin is top left. Missing pixels are zero, including alpha. Channels are 0–255. Nulls, out-of-bounds coordinates and empty COPY inputs fail.
- Specify `FRAMES` to prepend a frame index `t`. Each frame must have rows. Use consecutive indices from zero. Optional `t=-1` rows form a shared background. Order by frame and layer with a deterministic tie breaker and use one thread for overlays. Last row wins. The default delay is 80 ms (1–65535). LOOP defaults to 0 for continuous playback. RGB animations use lossless RGBA deltas.
- `png_agg(x,y,r,g,b,width,height)` returns one static RGB BLOB per group. Pass integral values, unique coordinates and constant dimensions within each group. Empty groups produce NULL. It retains sparse pixels per group. Use COPY for dense images.
- Maximum 16,777,216 pixels per canvas. COPY keeps the compressed output in memory (256 MiB limit), plus working frames and encoder buffers. Query sorting and aggregate state have separate memory costs. Input validation precedes file opening. Storage failures can still leave incomplete files.

## Browser

Run `rustup target add wasm32-unknown-emscripten` and `bash build.sh wasm`. The build uses Rust's wasm linker and produces `target/png.duckdb_extension.wasm`. Serve it at `/v1.5.6/wasm_eh/png.duckdb_extension.wasm` on your trusted local origin. See `browser.mjs` for a Chromium test using `@duckdb/duckdb-wasm@1.33.1-dev65.0` (engine v1.5.6).

```js
await db.open({allowUnsignedExtensions:true});
const c = await db.connect();
await c.query(`SET custom_extension_repository='${location.origin}'`);
await c.query('LOAD png');
await db.registerFileBuffer('red.png',new Uint8Array(0));
await c.query(`COPY (SELECT 0,0,255,0,0) TO 'red.png'
  (FORMAT PNG, WIDTH 1, HEIGHT 1, USE_TMP_FILE false)`);
const bytes = await db.copyFileToBuffer('red.png');
```

Use a fresh, empty registered buffer and disable temporary output for this in-memory filesystem. Alternatively return `png_agg` directly. The browser needs no JavaScript image encoder.

## Verification

`bash test.sh` runs formatting, Clippy, unit and SQL tests with FFmpeg. `bash run_faa.sh` adds a local integration benchmark with Node 26, npm, curl, FFmpeg, ffprobe and the WASM target. It expects the separate FAA reproduction directory `../faa-wasm` with `still.parquet`, `data/0.parquet` through `data/23.parquet`, ClickHouse `reference.png` and the truecolor `ch-day.png`. No flight data is bundled.

The benchmark compares decoded RGBA frames and timing, then compares browser and native files byte for byte. The original article's indexed-color animation is a different encoding and is not the pixel oracle. SQL and bitmap labels in `examples/faa.sql` adapt the [ClickHouse FAA example](https://github.com/ClickHouse/adsb.exposed/tree/faa-outage-2026-11-13/faa-outage-2026-11-13) and [article](https://clickhouse.com/blog/faa-outage-clickhouse-format-png).
