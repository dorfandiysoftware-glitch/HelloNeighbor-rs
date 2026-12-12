# HelloNeighbor-rs

An attempt to reimplement an early build of a stealth-horror game (Unreal Engine 4) in Rust.
Independent fan project, not affiliated with the game's authors. **No game files are in this
repository and none will be**: the engine reads data from the player's own legally obtained copy.

## Status
Stage 0 — research tooling.
- `hn-pak`: reads UE4 `.pak` archives of format version 3 (uncompressed, unencrypted entries):
  `info`, `list`, `extract`, `extract-all`.
- Checked on a real archive only by index statistics (3326 files, 0 encrypted, 0 compressed);
  reading actual file contents from it has **not been tested yet**.

- `neighbor-core`: our engine-independent neighbour brain: a point graph (types named after the original's
  `EPointType`) plus a state machine (idle / walk / activity / investigate noise / chase). It is **our design**,
  inspired by names found in the original (`docs/original-notes.md`), tested in simulation only; the original's
  real rules are not known yet and must be tuned by watching the original game.
- `hn-pak asset` / `strings`: read package headers and extract identifiers from the game exe.

## Usage
```
hn-pak info    "<game>\HelloNeighborReborn\Content\Paks\HelloNeighborReborn-WindowsNoEditor.pak"
hn-pak list    <pak> HelloNeighborReborn/Content/Sosed
hn-pak extract <pak> HelloNeighborReborn/Content/Sosed/BP_Sosed.uasset BP_Sosed.uasset
```
Extracted files are for your own research and must stay on your computer.

## License
Code: GPL-3.0-or-later (see LICENSE).
