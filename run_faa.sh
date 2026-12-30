#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
bash build.sh
duckdb -unsigned -bail -c "LOAD './target/png.duckdb_extension'" -f examples/faa.sql
frames(){ ffmpeg -v error -xerror -i "$1" -pix_fmt rgba -f framehash - | grep -v '^#'; }
frames ../faa-wasm/reference.png >target/reference.hash
frames target/still.png >target/still.hash
frames ../faa-wasm/ch-day.png >target/ch.hash
frames target/day.png >target/day.hash
[[ $(wc -l <target/day.hash) == 288 && $(wc -l <target/still.hash) == 1 ]]
cmp target/reference.hash target/still.hash
cmp target/ch.hash target/day.hash
ffprobe -v error -show_entries stream=width,height,r_frame_rate -of csv=p=0 target/day.png | grep -Fx '1456,930,25/2'
echo 'Native: reference still + all 288 frames match'
bash build.sh wasm
web=target/web
npm install --prefix "$web" --ignore-scripts --save-exact --no-audit --no-fund @duckdb/duckdb-wasm@1.33.1-dev65.0 playwright@1.66.1 esbuild@0.28.2 @sparticuz/chromium@158.0.1
dist=$web/node_modules/@duckdb/duckdb-wasm/dist
"$web/node_modules/.bin/esbuild" "$dist/duckdb-browser.mjs" --bundle --format=esm --outfile="$web/index.js"
cp "$dist/duckdb-browser-eh.worker.js" "$dist/duckdb-eh.wasm" "$web/"
p=$web/parquet.duckdb_extension.wasm
if [[ ! -s $p ]]; then curl --max-time 120 -fsSL https://extensions.duckdb.org/v1.5.6/wasm_eh/parquet.duckdb_extension.wasm -o "$p.part"; mv "$p.part" "$p"; fi
printf '33094a01b3a1dc27c4158f4c1fa13c45c240eea6ba07197a19a1925f002ca473  %s\n' "$p" | sha256sum -c -
timeout 180 node browser.mjs
cmp target/browser-still.png target/still.png
cmp target/browser-day.png target/day.png
cmp target/browser-agg.png target/still.png
echo 'Browser: COPY still, animation and png_agg match native bytes'
