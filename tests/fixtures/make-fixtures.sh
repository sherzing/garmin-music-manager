#!/bin/sh
# Makes the tiny audio files the library tests build their library trees from.
# Each is a one-second 440 Hz tone at a low rate, a few kilobytes.
# Run from anywhere: sh tests/fixtures/make-fixtures.sh (needs ffmpeg).
set -eu
cd "$(dirname "$0")"

tone() { # tone <output> <ffmpeg encoder options...>
    out=$1; shift
    ffmpeg -nostdin -loglevel error -y -f lavfi -i "sine=frequency=440:duration=1:sample_rate=8000" \
        -map_metadata -1 -fflags +bitexact -flags:a +bitexact "$@" "$out"
}

mp3="-ac 1 -c:a libmp3lame -b:a 8k"

# Untagged, one per format.
tone untagged.mp3 $mp3
tone untagged.m4a -ac 1 -c:a aac -b:a 16k
tone untagged.m4b -ac 1 -c:a aac -b:a 16k -f ipod
tone untagged.wav -ac 1 -c:a pcm_u8
tone untagged.flac -ac 1 -c:a flac
tone untagged.ogg -ac 1 -c:a libvorbis -ar 8000 -q:a 0
tone untagged.opus -ac 1 -c:a libopus -ar 8000 -b:a 6k
tone untagged.wma -ac 1 -c:a wmav2 -b:a 24k
tone alac.m4a -ac 1 -c:a alac

# Tagged.
tone morning.mp3 $mp3 -metadata title="Morning Song" -metadata artist="Fixture Band" \
    -metadata album="First Light" -metadata track=1
tone evening.mp3 $mp3 -metadata title="Evening Song" -metadata artist="Fixture Band" \
    -metadata album="First Light" -metadata track=2
tone rain.mp3 $mp3 -metadata title="Rain Song" -metadata artist="Other Band" \
    -metadata album="Second Wind" -metadata track=1
tone episode.mp3 $mp3 -metadata title="Episode One" -metadata artist="Fixture Host" \
    -metadata album="Fixture Show"
tone book.m4b -ac 1 -c:a aac -b:a 16k -f ipod -metadata title="Chapter One" \
    -metadata artist="Fixture Author" -metadata album="Fixture Book"
tone tagged.flac -ac 1 -c:a flac -metadata title="Flac Song" -metadata artist="Fixture Band" \
    -metadata album="First Light"

# Tagged, one per format the watch cannot play, for the converting tests.
tone tagged.ogg -ac 1 -c:a libvorbis -ar 8000 -q:a 0 -metadata title="Ogg Song" \
    -metadata artist="Fixture Band" -metadata album="Converted"
tone tagged.opus -ac 1 -c:a libopus -ar 8000 -b:a 6k -metadata title="Opus Song" \
    -metadata artist="Fixture Band" -metadata album="Converted"
tone tagged.wma -ac 1 -c:a wmav2 -b:a 24k -metadata title="Wma Song" \
    -metadata artist="Fixture Band" -metadata album="Converted"
tone tagged-alac.m4a -ac 1 -c:a alac -metadata title="Alac Song" \
    -metadata artist="Fixture Band" -metadata album="Converted"

# Cover art: an 8x8 red PNG, and a tagged FLAC that carries it.
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=8x8" -frames:v 1 \
    -fflags +bitexact -flags +bitexact cover.png
ffmpeg -nostdin -loglevel error -y -f lavfi -i "sine=frequency=440:duration=1:sample_rate=8000" \
    -i cover.png -map 0 -map 1 -map_metadata -1 -fflags +bitexact -flags:a +bitexact \
    -ac 1 -c:a flac -c:v copy -disposition:v attached_pic -metadata title="Covered Song" \
    -metadata artist="Fixture Band" -metadata album="Converted" covered.flac

# A file with an audio file's name but no audio in it: one second of video.
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=black:s=64x64:d=1:r=5" \
    -map_metadata -1 -fflags +bitexact -flags +bitexact -c:v libtheora -q:v 1 video-only.ogg
