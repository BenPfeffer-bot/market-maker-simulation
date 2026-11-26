#!/usr/bin/env bash
# Fetches the local voice models into data/voices (git-ignored), from their official public
# pages, and checks each against a pinned SHA-256. Nothing is fetched at run time.
#
#   tools/fetch_voices.sh speak    Piper and its two voices (the broker speaks)
#   tools/fetch_voices.sh listen   Parakeet and the sherpa-onnx library (push to talk)
#   tools/fetch_voices.sh          both
#
# Sources and licences (2026-11-25):
# - Piper voices: https://huggingface.co/rhasspy/piper-voices, revision 5ec43b18. The card of
#   each voice states its own terms (MODEL_CARD next to it).
# - piper-tts 1.8.0 (GPL-3.0): https://pypi.org/project/piper-tts/, run as its own process.
# - Parakeet TDT 0.6b v3 (NVIDIA, CC-BY-4.0: https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3),
#   int8 ONNX export of https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models
# - sherpa-onnx 2.0.3 static library (Apache-2.0):
#   https://github.com/k2-fsa/sherpa-onnx/releases/tag/v2.0.3
set -euo pipefail
cd "$(dirname "$0")/.."
dir="${INFL_VOICES_DIR:-data/voices}"
what="${1:-all}"
python="${PYTHON:-python3.13}"

sha() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

# fetch <url> <file> <sha256>: nothing under the final name unless the checksum is right.
fetch() {
  if [ -f "$2" ] && [ "$(sha "$2")" = "$3" ]; then echo "ok       $2"; return; fi
  echo "fetching $2"
  curl -fL --retry 3 -sS -o "$2.part" "$1"
  local got; got="$(sha "$2.part")"
  if [ "$got" != "$3" ]; then
    rm -f "$2.part"
    echo "checksum of $2 is $got, expected $3: not kept" >&2
    exit 1
  fi
  mv "$2.part" "$2"
}

speak() {
  mkdir -p "$dir"
  local base="https://huggingface.co/rhasspy/piper-voices/resolve/5ec43b186ef915a195d3ddbcfd9916e76c503c3f"
  fetch "$base/fr/fr_FR/siwis/medium/fr_FR-siwis-medium.onnx" "$dir/fr_FR-siwis-medium.onnx" \
    b1d946fd68d0347155fa59bce0a018924abbef3c1561181db45ca463d83963ef
  fetch "$base/fr/fr_FR/siwis/medium/fr_FR-siwis-medium.onnx.json" "$dir/fr_FR-siwis-medium.onnx.json" \
    3b3efdbcdcae930c40d8255527170ec5c87bf05e510b67f53d75fd028df40f43
  fetch "$base/en/en_GB/alan/medium/en_GB-alan-medium.onnx" "$dir/en_GB-alan-medium.onnx" \
    0a309668932205e762801f1efc2736cd4b0120329622adf62be09e56339d3330
  fetch "$base/en/en_GB/alan/medium/en_GB-alan-medium.onnx.json" "$dir/en_GB-alan-medium.onnx.json" \
    c0f0d124e5895c00e7c03b35dcc8287f319a6998a365b182deb5c8e752ee8c1e
  if [ ! -x "$dir/venv/bin/piper" ]; then
    echo "creating $dir/venv"
    "$python" -m venv "$dir/venv"
    "$dir/venv/bin/pip" install --quiet "piper-tts==1.8.0"
  fi
}

listen() {
  mkdir -p "$dir" data/voices/sherpa
  local name=sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8
  # The four files the recogniser reads, and what they must be.
  local model="$dir/parakeet"
  local sums=(
    "encoder.int8.onnx 1afbe69c1ffdabee94755f42e4daf1d93549131a3da11356bda84fcef0f2c479"
    "decoder.int8.onnx 0222a86147299d4dee90edf95b6d13827edb42ad8b7c9cf0b2582f030937c0b5"
    "joiner.int8.onnx cbd02f3696e9944970111fb439d9c3fd365a80374565f13f2b9c7007d253fc98"
    "tokens.txt d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"
  )
  right() {
    local line
    for line in "${sums[@]}"; do
      [ -f "$1/${line% *}" ] && [ "$(sha "$1/${line% *}")" = "${line#* }" ] || return 1
    done
  }
  if right "$model"; then
    echo "ok       $model"
  else
    # 487 MB, 670 MB unpacked. The archive is not kept.
    fetch "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/$name.tar.bz2" \
      "$dir/$name.tar.bz2" 1495e91b59d7fc53ddca91f3431758ec99f8fa253fdb0e1e851be0f72b14b0f9
    echo "unpacking $name"
    rm -rf "$model.part" && mkdir "$model.part"
    tar -xjf "$dir/$name.tar.bz2" -C "$model.part" --strip-components 1
    right "$model.part" || { echo "the files of $name are not the expected ones" >&2; exit 1; }
    rm -rf "$model" && mv "$model.part" "$model"
    rm -f "$dir/$name.tar.bz2"
  fi
  # The library the `listen` feature links with; `.cargo/config.toml` names this folder, so
  # that the build of the sherpa-onnx crate does not download it unchecked.
  local lib sum
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64)  lib=osx-arm64;     sum=c86468ad8f79b679550f0865cc1a67747f58b8cc8780623ed7d8367fd4b541a3 ;;
    Darwin-x86_64) lib=osx-x64;       sum=aa2669f175bc3b496788308e211e1bbb792ca7ba654f79db69bf20bef1d597a0 ;;
    Linux-x86_64)  lib=linux-x64;     sum=f927e695d29b8c7ea3fda97eed215204b210fd57f9faf990a93377bac098ad57 ;;
    Linux-aarch64) lib=linux-aarch64; sum=11f9860fd4dc18af397a493ee9bcb88d18c6ba1b235fb3041ec1a3ef6522364b ;;
    *) echo "no sherpa-onnx library for $(uname -sm)" >&2; exit 1 ;;
  esac
  local archive="sherpa-onnx-v2.0.3-$lib-static-lib.tar.bz2"
  fetch "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/$archive" \
    "data/voices/sherpa/$archive" "$sum"
}

case "$what" in
  speak) speak ;;
  listen) listen ;;
  all) speak; listen ;;
  *) echo "usage: $0 [speak|listen|all]" >&2; exit 2 ;;
esac
echo "done: $dir"
