#!/bin/sh
set -eu

CLIPPY_CONF_DIR="$PWD/tools/architecture" cargo clippy --locked --lib -- \
    --cfg didakt_architecture \
    -D clippy::disallowed-types -D clippy::disallowed-methods \
    -D clippy::disallowed-macros
