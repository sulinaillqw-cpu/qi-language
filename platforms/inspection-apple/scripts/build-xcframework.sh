#!/usr/bin/env bash
set -euo pipefail

# Build QiInspectionCore.xcframework for macOS (arm64+x86_64) and iOS (device + simulator).
# Requires macOS with Xcode command-line tools and the Apple Rust targets installed.
REPO_ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
OUT_DIR="${1:-$REPO_ROOT/dist/apple-xcframework}"
HEADER_DIR="$REPO_ROOT/crates/qi_inspection_apple/include"

TARGETS=(
  "aarch64-apple-darwin"
  "x86_64-apple-darwin"
  "aarch64-apple-ios"
  "aarch64-apple-ios-sim"
)

for target in "${TARGETS[@]}"; do
  rustup target add "$target" >/dev/null 2>&1 || true
  cargo build --manifest-path "$REPO_ROOT/Cargo.toml" -p qi_inspection_apple --release --target "$target"
done

mkdir -p "$OUT_DIR/macos-universal"
lipo -create \
  "$REPO_ROOT/target/aarch64-apple-darwin/release/libqi_inspection_apple.a" \
  "$REPO_ROOT/target/x86_64-apple-darwin/release/libqi_inspection_apple.a" \
  -output "$OUT_DIR/macos-universal/libqi_inspection_apple.a"

rm -rf "$OUT_DIR/QiInspectionApple.xcframework"
xcodebuild -create-xcframework \
  -library "$OUT_DIR/macos-universal/libqi_inspection_apple.a" -headers "$HEADER_DIR" \
  -library "$REPO_ROOT/target/aarch64-apple-ios/release/libqi_inspection_apple.a" -headers "$HEADER_DIR" \
  -library "$REPO_ROOT/target/aarch64-apple-ios-sim/release/libqi_inspection_apple.a" -headers "$HEADER_DIR" \
  -output "$OUT_DIR/QiInspectionApple.xcframework"

echo "Built $OUT_DIR/QiInspectionApple.xcframework"
