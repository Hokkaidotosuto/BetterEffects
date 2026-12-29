cargo test --locked -p bae-media --test uneven_movies -- --nocapture 2>&1 | grep -a "parts\|are wrong\|^test \|test result\|^error\|panicked" | cut -c1-400
