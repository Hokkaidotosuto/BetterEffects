export PYTHONUTF8=1; pip install imageio-ffmpeg --quiet
gh release download v0.2.6 -R FELIXDAD/BetterEffects -p '*windows.zip' -D old && (cd old && 7z x -y *.zip > /dev/null); B=$(find old -iname 'bae.exe' | head -1); echo "0.2.6: $B"
python -u zz_frag.py frag "$(cygpath -w "$PWD/$B")" 2>&1 | cut -c1-1500; cp crates/bae-media/tests/fixtures/{pieces,fragmented}.mp4 frag/ 2>/dev/null
cat zz_frag.rs >> crates/bae-media/src/media_foundation/tests.rs; export BAE_FRAG=$(cygpath -w "$PWD/frag")
cargo test --locked -p bae-media --lib -- --ignored --nocapture zz_fragments 2>&1 | grep -a "FRAG\|^error\|^  *-->\|panicked\|test result" | cut -c1-2600; true
