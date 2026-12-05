Caecilia for Linux
==================

An open-source virtual pipe organ. No samples: every pipe is calculated as it
sounds. This is an early alpha: the sound is the main work in progress.

What is in this folder
----------------------

  caecilia                 the standalone application (x86_64)
  caecilia.desktop         its menu entry
  caecilia.png             its icon (512 x 512)
  plugins/Caecilia.clap    the instrument as a CLAP plugin
  plugins/Caecilia.vst3/   the instrument as a VST 3 plugin
  BUILD-INFO.txt           what it was built from (the exact commits)
  LICENSE, NOTICE, THIRD_PARTY_NOTICES.md

The application carries everything it needs, including the Bach demonstrations:
no data files have to be installed beside it.

What you need
-------------

  * A 64-bit Intel/AMD Linux (x86_64) with glibc 2.35 or newer (Ubuntu 22.04,
    Debian 12, Fedora 36 or newer will do).
  * An X11 session, or Wayland with XWayland. The console does not talk to
    Wayland directly yet.
  * ALSA's library, libasound.so.2 (package "libasound2" on Debian and Ubuntu,
    "alsa-lib" on Fedora and Arch). Sound and MIDI go through ALSA; PipeWire and
    PulseAudio systems normally offer it through their ALSA compatibility.

Run it
------

  chmod +x caecilia
  ./caecilia

Choose the sound card and the MIDI keyboards on the console's Settings > Audio
page. The session (organ, drawstops, pistons, level) is kept in
~/.config/caecilia/session.txt and restored on the next start. Closing the
window quits.

To play an organ file of your own, put it in ~/.config/caecilia/organs (make
the folder if it is not there): the console's Organs page lists every
.organ.json there, beside the organs the instrument carries, and plays the one
you choose. Its "Open file..." button opens one from any folder through your
desktop's file dialog (the XDG desktop portal). Or name it when you start:

  ./caecilia --organ my-organ.organ.json

Without a window, from the terminal: ./caecilia --no-window

Add it to your menu
-------------------

  mkdir -p ~/.local/bin ~/.local/share/applications \
           ~/.local/share/icons/hicolor/512x512/apps
  cp caecilia ~/.local/bin/
  cp caecilia.desktop ~/.local/share/applications/
  cp caecilia.png ~/.local/share/icons/hicolor/512x512/apps/

~/.local/bin must be in your PATH for the menu entry to find it. Log out and in
again if the menu does not show it.

Install the plugins
-------------------

  mkdir -p ~/.clap ~/.vst3
  cp plugins/Caecilia.clap ~/.clap/
  cp -r plugins/Caecilia.vst3 ~/.vst3/

Then rescan plugins in your host. To remove them, delete those two files.

Known limits of this build
--------------------------

  * "Open file..." needs the desktop's file dialog service
    (xdg-desktop-portal with a backend such as xdg-desktop-portal-gtk); without
    it, and in the plugins' console inside a host, the Organs page says to put
    the file in the organs folder instead.
  * The plugins load and sound in a plain test host, and their console opens
    inside a host's X11 window and keeps running there, resized, closed and
    opened again: every build is checked that way, on a virtual X server.
    They have not been tried in a Linux DAW yet.
  * X11 only (through XWayland on Wayland), as said above.
  * The window sets no icon of its own: your taskbar may show a generic one
    until the menu entry above is installed.
  * x86_64 only; no installer or package for any distribution yet.

Report problems, with your distribution and desktop, at
https://github.com/alessonqueirozdev-hub/Caecilia/issues
