#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
bash build.sh
sql(){ duckdb -unsigned -bail -list -noheader -c "LOAD './target/png.duckdb_extension'; $1"; }
reject(){
 if sql "$1" >target/error.log 2>&1; then echo "unexpected success: $1"; exit 1; fi
 grep -Fq "$2" target/error.log || { cat target/error.log; exit 1; }
}
pixels(){ ffmpeg -v error -xerror -i "$1" -vsync 0 -pix_fmt rgba -f rawvideo - | od -An -tx1 -v | tr -d ' \n'; }
sql "COPY (SELECT 0,0,200) TO 'target/gray.png' (FORMAT PNG, WIDTH 2, HEIGHT 1)"
[[ $(pixels target/gray.png) == c8c8c8ff000000ff ]]
sql "COPY (SELECT 1,0,1,2,3,128) TO 'target/rgba.png' (FORMAT PNG, WIDTH 2, HEIGHT 1)"
[[ $(pixels target/rgba.png) == 0000000001020380 ]]
sql "COPY (VALUES (-1,0,0,7,8,9),(0,1,0,255,0,0),(1,0,0,0,255,0)) TO 'target/two.png' (FORMAT PNG,WIDTH 2,HEIGHT 1,FRAMES 2,FRAME_MS 80,LOOP 2)"
[[ $(pixels target/two.png) == 070809ffff0000ff00ff00ff000000ff ]]
sql "COPY (SELECT png_agg(i,0,i,0,0,2,1) FROM range(2) t(i)) TO 'target/agg.png' (FORMAT BLOB)"
[[ $(pixels target/agg.png) == 000000ff010000ff ]]
[[ $(sql 'SELECT count(*) FROM (SELECT i%20, png_agg(i//20,0,0,0,0,5000,1) img FROM range(100000) t(i) GROUP BY 1) WHERE octet_length(img)>20') == 20 ]]
[[ $(sql 'SELECT png_agg(0,0,0,0,0,1,1) IS NULL WHERE false') == true ]]
reject 'SELECT png_agg(0,0,1,2,3,1,1) FROM range(2)' 'distinct coordinates'
reject 'SELECT png_agg(i,0,1,2,3,i+1,1) FROM range(2) t(i)' 'inconsistent PNG dimensions'
reject 'SELECT png_agg(NULL,0,1,2,3,1,1)' 'NULL pixel'
reject "COPY (SELECT -1,0,1) TO 'target/gray.png' (FORMAT PNG,WIDTH 1,HEIGHT 1)" 'outside canvas'
[[ $(pixels target/gray.png) == c8c8c8ff000000ff ]]
reject "COPY (SELECT 0,0,256) TO 'target/bad.png' (FORMAT PNG,WIDTH 1,HEIGHT 1)" 'channel outside'
reject "COPY (SELECT 0,0,1) TO 'target/bad.png' (FORMAT PNG,WIDTH 1,HEIGHT 20000000)" 'maximum 16777216'
reject "COPY (SELECT 0,0,1) TO 'target/bad.png' (FORMAT PNG,WIDTH 1,HEIGHT 1,FOO 2)" 'unknown PNG option'
reject "COPY (SELECT 0,0,1.5) TO 'target/bad.png' (FORMAT PNG,WIDTH 1,HEIGHT 1)" 'integer'
reject "COPY (SELECT 0,0,0,1) TO 'target/bad.png' (FORMAT PNG,WIDTH 1,HEIGHT 1,FRAMES 2)" 'missing frames'
reject "COPY (SELECT 1,0,0,1) TO 'target/bad.png' (FORMAT PNG,WIDTH 1,HEIGHT 1,FRAMES 2)" 'consecutive'
echo 'Native SQL tests passed'
