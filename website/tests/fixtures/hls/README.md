# HLS decoding fixture

Sixteen-second synthetic FFmpeg test pattern, 320×180, 30 FPS, H.264 with no audio.
Contains eight two-second MPEG-TS segments (named `.bin` to avoid TypeScript scanning
binary `.ts` files). No user media or third-party content is included.

Generated from this directory with:

```bash
ffmpeg -f lavfi -i 'testsrc2=size=320x180:rate=30' -t 16 \
  -c:v libx264 -preset fast -crf 30 -g 60 -keyint_min 60 -sc_threshold 0 \
  -an -f hls -hls_time 2 -hls_playlist_type vod \
  -hls_segment_filename segment%02d.ts fixture.m3u8
# Rename the eight .ts segments to .bin and update the playlist suffixes.
```

These fixtures are test-only and never copied into the production bundle.
