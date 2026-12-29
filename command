export PYTHONUTF8=1; pip install imageio-ffmpeg --quiet; F=$(python -c "import imageio_ffmpeg; print(imageio_ffmpeg.get_ffmpeg_exe())"); export BAE_HOME=$(cygpath -w "$RUNNER_TEMP/baehome"); mkdir -p "$BAE_HOME" even; export BAE_EVEN=$(cygpath -w "$PWD/even")
S="-f lavfi -i testsrc2=s=320x180:r="; H="-f lavfi -i testsrc2=s=1920x1080:r="
"$F" -v error -y ${H}30:d=2 -c:v libx264 -preset veryfast -pix_fmt yuv420p -g 30 -bf 2 even/m-1080.mp4; "$F" -v error -y ${S}24000/1001:d=3 -c:v libx264 -bf 2 -use_editlist 0 even/m-no-edits.mp4
M=crates/bae-media/src; mkdir -p after/mf after/comp; cp $M/media_foundation/{mod,platform,trim}.rs after/mf/; cp $M/component/{queue,reader,ffi}.rs after/comp/
cargo test --locked -p bae-media --test zz_even install 2>&1 | grep -a "test result\|^error\|panicked"
for way in before after; do echo "######## $way at $SECONDS s"; cp $way/mf/*.rs $M/media_foundation/; cp $way/comp/*.rs $M/component/; touch $M/media_foundation/*.rs $M/component/*.rs
cargo test --locked -p bae-media --test zz_even -- --nocapture --test-threads 1 even_as 2>&1 | grep -v "Compiling\|Download" > "$OUT/even-$way.txt"; grep -a "EVEN " "$OUT/even-$way.txt" | sed 's/^.*EVEN/EVEN/' | sort > "$OUT/$way.list"; wc -l < "$OUT/$way.list"; grep -a "test result\|^error\|panicked" "$OUT/even-$way.txt"; done
diff "$OUT/before.list" "$OUT/after.list" && echo "EVEN MOVIES ARE THE SAME"; echo "at $SECONDS s";
echo "== uneven at $SECONDS s"; cargo test --locked -p bae-media --test uneven_movies -- --nocapture --include-ignored 2>&1 | grep -a "parts\|are wrong\|^test \|test result\|^error\|panicked" | cut -c1-400
echo "== lib at $SECONDS s"; cargo test --locked -p bae-media --lib 2>&1 | grep -a "FAILED\|panicked\|^error\|test result"
echo "== fragments at $SECONDS s"
python -u zz_frag.py frag 2>&1 | cut -c1-1500; cp crates/bae-media/tests/fixtures/{pieces,fragmented}.mp4 frag/ 2>/dev/null
cat zz_frag.rs >> crates/bae-media/src/media_foundation/tests.rs; export BAE_FRAG=$(cygpath -w "$PWD/frag")
cargo test --locked -p bae-media --lib -- --ignored --nocapture zz_fragments 2>&1 | grep -a "FRAG\|^error\|^  *-->\|panicked\|test result" | cut -c1-2600;
true
