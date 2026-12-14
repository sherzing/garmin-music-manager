garmin-music-manager
====================

Copies music, podcasts and audiobooks from this computer onto a Garmin
watch over the USB cable. It runs as a small local program; you use it
in the browser. This package is for Apple-silicon Macs.

Install
  1. Unpack the archive (double-click it, or: tar -xzf <archive>).
  2. In Terminal, in the unpacked folder:  ./setup.sh
     It asks for your music folder (default ~/Music) and, optionally,
     podcast, audiobook and playlist folders, and whether to start the
     app at login. No password is needed; nothing goes outside your
     home folder.  ./setup.sh --help  lists the options.
  3. Open the page it names, by default http://127.0.0.1:8377/

Converting
  Files the watch cannot play (FLAC, Ogg, Opus, ...) are converted with
  ffmpeg. Without it they are not copied. Get it with:  brew install ffmpeg

The watch
  - On the watch, set USB Mode to MTP.
  - Quit Garmin Express (and Android File Transfer): only one program
    can hold the watch at a time.

Update
  Unpack the newer package and run its ./setup.sh again. Your config is
  kept; the program is replaced and the app restarted.

Remove
  ./setup.sh --uninstall
  This removes the program and the login item. Your config and your
  library (with the app's state in it) stay.

Where things are
  Program  ~/.local/bin/gmm
  Config   ~/.config/garmin-music-manager/config.toml
  Log      ~/Library/Logs/garmin-music-manager.log
