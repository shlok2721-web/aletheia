#!/usr/bin/env bash
# Regenerates assets/aletheia-icons.gresource.xml from whatever files
# currently exist under assets/icons/svg and assets/icons/svg-accent.
# Run this after adding/removing/renaming an icon file, then update the
# `icon_enum!` macro invocation in src/lib.rs to match (there's a unit
# test, `all_contains_every_variant_exactly_once`, that pins the current
# count at 52 — bump it when you change the icon set, and it's worth
# adding a small `#[cfg(test)]` check that walks assets/icons/svg and
# diffs file stems against IconName::ALL, mirroring the CI-less version of
# that check already done by hand when this crate was first written).
set -euo pipefail
cd "$(dirname "$0")/.."

{
  echo '<?xml version="1.0" encoding="UTF-8"?>'
  echo '<gresources>'
  echo '  <gresource prefix="/org/aletheia/Aletheia/icons">'
  for f in assets/icons/svg/*.svg; do
    name=$(basename "$f")
    echo "    <file compressed=\"true\" alias=\"svg/${name}\">icons/svg/${name}</file>"
  done
  for f in assets/icons/svg-accent/*.svg; do
    name=$(basename "$f")
    echo "    <file compressed=\"true\" alias=\"svg-accent/${name}\">icons/svg-accent/${name}</file>"
  done
  echo "    <file compressed=\"true\" alias=\"sprite.svg\">icons/sprite.svg</file>"
  echo '  </gresource>'
  echo '</gresources>'
} > assets/aletheia-icons.gresource.xml

echo "Regenerated assets/aletheia-icons.gresource.xml"
