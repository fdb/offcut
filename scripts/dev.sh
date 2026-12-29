#!/bin/sh
# Starts Offcut from the source, with its own settings in target/dev-data. It begins with
# the simulated machine and without a model key. Arguments go to the app, such as --list-scenes.
set -eu
cd "$(dirname "$0")/.."
export OFFCUT_DATA="$PWD/target/dev-data"
exec cargo run -p offcut -- "$@"
