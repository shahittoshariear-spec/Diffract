#!/bin/sh
# Builds the release executable and the self-contained Windows installer
# -> dist/diffract.exe, dist/setup.exe
set -e
cd "$(dirname "$0")/.."
cargo build --release
mkdir -p dist
cp target/release/diffract.exe dist/diffract.exe
gzip -c -9 dist/diffract.exe > dist/diffract.exe.gz
powershell -NoProfile -Command "& 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe' /nologo /target:winexe /optimize+ /out:dist\setup.exe /win32icon:assets\icons\diffract.ico /resource:dist\diffract.exe.gz,diffract.exe.gz /r:System.Windows.Forms.dll /r:System.Drawing.dll /r:System.dll /r:System.IO.Compression.dll installer\Setup.cs"
rm -f dist/diffract.exe.gz
echo "Built dist/diffract.exe and dist/setup.exe"
