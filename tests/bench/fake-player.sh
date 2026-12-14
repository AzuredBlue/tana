#!/usr/bin/env bash
# A harmless "player" for TANA_FAKE_PLAYER: records the episode path it was asked to play in
# $TANA_FAKE_OUT (default: fake-player.log in the current folder) and exits at once.
echo "$*" >>"${TANA_FAKE_OUT:-fake-player.log}"
