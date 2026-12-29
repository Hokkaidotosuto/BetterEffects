mkdir -p /tmp/f; cat > /tmp/f/clang-cl <<"X"
#!/bin/bash
prev=; for a in "$@"; do case "$a" in -Fo*|/Fo*) : > "${a:3}";; -out:*|/out:*|-OUT:*|/OUT:*) printf "!<arch>
" > "${a:5}";; esac; [ "$prev" = -o ] && : > "$a"; prev=$a; done; exit 0
X
cp /tmp/f/clang-cl /tmp/f/llvm-lib; chmod +x /tmp/f/*; export T=x86_64-pc-windows-msvc CC_x86_64_pc_windows_msvc=/tmp/f/clang-cl CXX_x86_64_pc_windows_msvc=/tmp/f/clang-cl AR_x86_64_pc_windows_msvc=/tmp/f/llvm-lib; rustup target add $T

cargo clippy --locked --target $T -p bae-media --all-targets 2>&1 | grep -a -A12 "^error\|^warning" | grep -v "zz_\|Compiling" | head -90; cargo clippy --locked -p bae-media --all-targets -- -D warnings 2>&1 | tail -2; cargo test --locked -p bae-media --lib yuv 2>&1 | grep -a "^test \|test result\|^error"
