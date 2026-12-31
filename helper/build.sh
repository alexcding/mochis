#!/bin/bash
# Builds the computer-use helper into the folder given. It comes from Alma's helper (MIT, see LICENSE-Alma.txt).
set -euo pipefail
cd "$(dirname "$0")"
out="${1:?Give a file to build}"
sources=(main.swift Protocol.swift FeatureFlags.swift ElementStore.swift AXBridge.swift EventDispatch.swift RemoteControl.swift LockScreen.swift RemoteSession.swift RemoteScroll.swift RemoteWindows.swift DisplayModes.swift FocusStealth.swift ActionCursor.swift AppStateDiff.swift TypeVerification.swift VictimObservation.swift AppCommandRegistry.swift ForbiddenTargets.swift PeerGate.swift MenuShortcuts.swift VisualIndex.swift WindowList.swift AppUsage.swift Capture.swift Overlay.swift PIPWindow.swift MCPServer.swift AppshotEvents.swift BareModifierMonitor.swift Appshot.swift VideoStream.swift Daemon.swift)
swiftc "${sources[@]/#/src/}" \
  -framework AppKit -framework ApplicationServices -framework AVFoundation -framework Carbon -framework IOKit \
  -framework CoreGraphics -framework CoreMedia -framework CoreServices -framework CoreVideo -framework ImageIO \
  -framework Network -framework ScreenCaptureKit -framework Security -framework VideoToolbox -framework Vision \
  -target "$(uname -m)-apple-macosx13.0" -O -o "$out"
