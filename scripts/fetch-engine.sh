#!/bin/sh
# Fetches the tinyasr engine (pinned commit, without its 2 GB of models) into vendor/tinyasr, with the models this app
# uses gzipped: the app downloads them at its first start (src/model.rs, whose pinned REV and checksums a test checks
# against these).
set -eu
# Git Bash on Windows would turn the sparse-checkout patterns, which start with /, into Windows paths.
export MSYS_NO_PATHCONV=1
REV=25cfa0b2a486b4f72b5fd59fdd8c86367a8870b6
MODELS="en-ru-uk.tzf silero_vad.onnx tinypar.tpar"
cd "$(dirname "$0")/.."

if [ "$(git -C vendor/tinyasr rev-parse HEAD 2>/dev/null)" != "$REV" ]; then
  rm -rf vendor/tinyasr
  git clone -q --filter=blob:none --no-checkout https://github.com/dkaraush/tinyasr.git vendor/tinyasr
  git -C vendor/tinyasr sparse-checkout set --no-cone '/*' '!/models/*'
  for m in $MODELS; do git -C vendor/tinyasr sparse-checkout add "/models/$m.gz"; done
  git -C vendor/tinyasr checkout -q "$REV"
fi

