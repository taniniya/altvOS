#!/usr/bin/env bash
# Run all JVM checks with the same resources and SDK level as the Android app.
set -euo pipefail
cd "$(dirname "$0")/.."
sdk="${ANDROID_HOME:?Set ANDROID_HOME to the Android SDK}"
android="$sdk/platforms/android-35/android.jar"
variant="${1:-release}"
case "$variant" in debug) task=Debug ;; release) task=Release ;; *) exit 2 ;; esac
classes="app/build/intermediates/javac/$variant/compile${task}JavaWithJavac/classes"
if [[ ! -f "$classes/com/altvos/Shelf.class" ]]; then
    echo "Compile the $variant variant before running tests." >&2
    exit 1
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
javac -encoding UTF-8 -cp "$classes:$android" -d "$work" scripts/*Test.java
for test in scripts/*Test.java; do
    echo "Running ${test##*/}"
    java -ea -cp "$work:$classes:$android" "com.altvos.$(basename "$test" .java)"
done
