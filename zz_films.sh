export PYTHONUTF8=1; pip install imageio-ffmpeg --quiet; F=$(python -c "import imageio_ffmpeg; print(imageio_ffmpeg.get_ffmpeg_exe())"); export BAE_HOME=$(cygpath -w "$RUNNER_TEMP/baehome"); mkdir -p "$BAE_HOME" even; export BAE_EVEN=$(cygpath -w "$PWD/even")
S="-f lavfi -i testsrc2=s=320x180:r="; H="-f lavfi -i testsrc2=s=1920x1080:r="
"$F" -v error -y ${S}30000/1001:d=3 -c:v libx264 -bf 3 even/m-h264.mkv; "$F" -v error -y ${S}25:d=3 -c:v libx264 -bf 2 even/m-h264.ts; "$F" -v error -y ${S}24000/1001:d=3 -c:v libx265 -x265-params log-level=error even/m-h265.mkv; "$F" -v error -y ${S}60:d=2 -c:v libvpx-vp9 -b:v 1M even/m-vp9.webm; "$F" -v error -y ${S}25:d=3 -c:v mjpeg even/m-mjpeg.avi
"$F" -v error -y ${S}25:d=3 -c:v libx264 -flags +ildct+ilme -x264-params tff=1:bframes=2 even/m-interlaced.mts
"$F" -v error -y ${H}30:d=2 -c:v libx264 -preset veryfast -pix_fmt yuv420p -g 30 -bf 2 even/m-1080.mp4; "$F" -v error -y ${H}60000/1001:d=1 -c:v libx264 -preset veryfast -pix_fmt yuv420p -g 30 -bf 0 even/m-1080-5994.mp4; "$F" -v error -y ${H}25:d=2 -c:v libx265 -x265-params log-level=error -tag:v hvc1 -preset veryfast -pix_fmt yuv420p even/m-1080-h265.mp4; "$F" -v error -y ${S}24000/1001:d=3 -c:v libx264 -bf 2 -use_editlist 0 even/m-no-edits.mp4
ls even; M=crates/bae-media/src; mkdir -p after/mf after/comp; cp $M/media_foundation/{mod,platform,trim}.rs after/mf/; cp $M/component/{queue,reader,ffi}.rs after/comp/
T() { grep -a "^test \|test result\|^error\|panicked\|are wrong\|^warning: unused" | cut -c1-420; }
cargo test --locked -p bae-media --test zz_even install 2>&1 | T
for way in before after; do echo "######## $way at $SECONDS s"; cp $way/mf/*.rs $M/media_foundation/; cp $way/comp/*.rs $M/component/; touch $M/media_foundation/*.rs $M/component/*.rs
cargo test --locked -p bae-media --test zz_even -- --nocapture --test-threads 1 even_ 2>&1 | grep -v "Compiling\|Download" > "$OUT/even-$way.txt"; grep -a "^EVEN\|EVEN " "$OUT/even-$way.txt" | sed 's/^.*EVEN/EVEN/' | sort > "$OUT/$way.list"; wc -l < "$OUT/$way.list"; T < "$OUT/even-$way.txt"
if [ $way = after ]; then diff "$OUT/before.list" "$OUT/after.list" && echo "EVEN MOVIES ARE THE SAME"; cat "$OUT/after.list"
echo "== uneven"; cargo test --locked -p bae-media --test uneven_movies -- --nocapture --include-ignored 2>&1 | grep -a "pictures,\|are wrong\|^test \|test result\|^error\|panicked" | cut -c1-300
echo "== component queue"; cargo test --locked -p bae-media --lib -- --ignored component::queue 2>&1 | T
echo "== all of bae-media at $SECONDS s"; cargo test --locked -p bae-media --no-fail-fast 2>&1 | grep -a "FAILED\|failed\|test result\|panicked\|^error" | cut -c1-300; fi
cargo build --locked -p bae 2>&1 | tail -1; echo "built at $SECONDS s"
for kind in mp4 mkv h265; do [ $way$kind = beforemp4 ] || [ $way$kind = beforemkv ] || { o="--$kind"; [ $kind = mp4 ] && o=""; echo "---- $way, $kind"; python -u tools/media/uneven_movies.py target/debug/bae.exe "$OUT/$way-$kind" $o > "$OUT/$way-$kind.txt" 2>&1; echo "exit $?"; grep -a "pictures in\|frames for\|wrong\|farthest\|bars\|RESULT\|Error" "$OUT/$way-$kind.txt" | cut -c1-300; }; done; done
echo "== clippy at $SECONDS s"; rm crates/bae-media/tests/zz_even.rs; git checkout -q -- $M/media_foundation/tests.rs; cargo clippy --locked -p bae-media --all-targets -- -D warnings 2>&1 | grep -a "^error\|^warning\|Finished\|-->" | head -20
find "$OUT" -name "*.mp4" -size +5M -delete; true
