#!/bin/sh
# Fetches the tinyasr engine (pinned commit, without its 2 GB of models) into vendor/tinyasr
# and the models this app uses into models/.
set -eu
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

mkdir -p models
for m in $MODELS; do
  # The models belong to the pinned commit: a new REV fetches them again. Unpacked to a temporary file first, so an
  # interrupted run never leaves a truncated model behind.
  if [ ! -f "models/$m" ] || [ "$(cat models/.rev 2>/dev/null)" != "$REV" ]; then
    gunzip -c "vendor/tinyasr/models/$m.gz" > "models/$m.tmp" || exit 1
    mv "models/$m.tmp" "models/$m"
  fi
done
echo "$REV" > models/.rev
