#!/usr/bin/env bash
# Cloud-only synthetic fixture shared by Chromium and real native WebKit gates.
set -euo pipefail
output=${1:?expected output WebM path}
mkdir -p -- "$(dirname -- "$output")"
tracks=$(mktemp -t ch-sticker-tracks-XXXXXXXX)
trap 'rm -f -- "$tracks"' EXIT
# Distinct sticker fixture: VP9 plus real alpha, never substitute the VP8 History clip.
ffmpeg -nostdin -hide_banner -loglevel error \
  -f lavfi -i 'color=c=black@0.0:s=512x512:r=30:d=2,format=yuva420p' \
  -f lavfi -i 'color=c=red:s=64x64:r=30:d=2,format=yuva420p' \
  -filter_complex "[0:v][1:v]overlay=x='64+160*t':y=224:format=auto,format=yuva420p[v]" \
  -map '[v]' -c:v libvpx-vp9 -lossless 1 -deadline realtime -cpu-used 8 \
  -threads 2 -g 30 -auto-alt-ref 0 -pix_fmt yuva420p -an -t 2 \
  "$output"
ffprobe -v error -show_streams -of json "$output" \
  > "$tracks"
python3 - "$tracks" <<'PYCODE'
import json,sys
streams=json.load(open(sys.argv[1]))['streams']
assert len(streams)==1
video=streams[0]
assert video['codec_type']=='video' and video['codec_name']=='vp9'
assert video['width']==512 and video['height']==512
assert any(k.lower()=='alpha_mode' and str(v)=='1' for k,v in video.get('tags',{}).items())
print('native-sticker-codec: encoded VP9/512x512/AlphaMode1/noaudio verified; WebKit pixels still required')
PYCODE
