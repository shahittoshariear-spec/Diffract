#!/bin/sh
python scripts/testserver.py 8791 > /tmp/dftest/server.log 2>&1 &
SRV=$!
rm -rf /tmp/dftest/guihome7 /tmp/dftest/guidl7
mkdir -p /tmp/dftest/guihome7
DIFFRACT_HOME=/tmp/dftest/guihome7 target/debug/diffract.exe > /tmp/dftest/gui7.log 2>&1 &
GUI=$!
sleep 6
curl -s -X POST http://127.0.0.1:32145/add -H 'Content-Type: application/json' -d '{"url":"http://127.0.0.1:8791/file.bin","folder":"C:/Users/shahi/AppData/Local/Temp/dftest/guidl7","autoStart":true}' > /dev/null
curl -s -X POST http://127.0.0.1:32145/add -H 'Content-Type: application/json' -d '{"url":"http://127.0.0.1:8791/small.txt","folder":"C:/Users/shahi/AppData/Local/Temp/dftest/guidl7","autoStart":true}' > /dev/null
sleep 2
powershell -NoProfile -File scripts/screenshot.ps1 -Out 'C:\Users\shahi\AppData\Local\Temp\dftest\shot3.png'
powershell -NoProfile -File scripts/screenshot.ps1 -Out 'C:\Users\shahi\AppData\Local\Temp\dftest\shot4.png' -ClickDx 250 -ClickDy 57
kill $GUI $SRV 2>/dev/null
cp /tmp/dftest/shot3.png ./shot3.png
cp /tmp/dftest/shot4.png ./shot4.png
echo DONE4
