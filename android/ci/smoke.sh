#!/usr/bin/env bash
# Installs the APK in the emulator, taps "Sign in with Google" and records what happens.
set -u
PKG=com.asmitlabs.foyer
OUT=smoke-out
mkdir -p "$OUT"

adb install -r foyer.apk | tee "$OUT/install.txt"
adb shell pm grant "$PKG" android.permission.POST_NOTIFICATIONS
adb logcat -c
adb shell am start -n "$PKG/.MainActivity" | tee "$OUT/start.txt"
sleep 10
adb exec-out screencap -p > "$OUT/1-launch.png"

# Find the button by its text in the UI tree and tap its centre.
adb shell uiautomator dump /sdcard/ui.xml >/dev/null 2>&1
adb pull /sdcard/ui.xml "$OUT/ui.xml" >/dev/null 2>&1
python3 - <<'EOF' > "$OUT/tap.txt"
import re, subprocess
xml = open("smoke-out/ui.xml", encoding="utf-8").read()
m = re.search(r'text="Sign in with Google"[^>]*bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"', xml)
if not m:
    print("button not found")
else:
    x1, y1, x2, y2 = map(int, m.groups())
    cx, cy = (x1 + x2) // 2, (y1 + y2) // 2
    print(f"tapping {cx},{cy}")
    subprocess.run(["adb", "shell", "input", "tap", str(cx), str(cy)])
EOF
cat "$OUT/tap.txt"
sleep 8
adb exec-out screencap -p > "$OUT/2-after-tap.png"

echo "app process alive: $(adb shell pidof $PKG || echo NO)" | tee "$OUT/alive.txt"
adb logcat -d -b crash > "$OUT/crash.log" 2>&1
adb logcat -d -s AndroidRuntime:E DEBUG:E "$PKG":V > "$OUT/runtime.log" 2>&1
adb logcat -d > "$OUT/full.log" 2>&1
echo "--- crash buffer ---"
head -60 "$OUT/crash.log"
echo "--- runtime errors ---"
head -60 "$OUT/runtime.log"
exit 0
