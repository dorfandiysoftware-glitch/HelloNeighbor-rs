# What the original build tells us (Alpha 1, observed from file names and identifiers only)

Sources: the asset package headers (`hn-pak asset`) and identifier strings in the shipped executable
(`hn-pak strings`). No code was disassembled; everything below that says *guess* is a guess.

## Facts (names seen)
- Native classes: `ASosed`, `ASosedAIController`, `USosedPathFollowingComponent`, `Door`, and components
  `ActionComponent`, `FlatComponent`, `HelperComponent`, `WaterComponent`.
- `EPointType`: `PT_Empty`, `PT_Important`, `PT_Barricade`, `PT_Room`, `PT_Ambush`, `PT_SosedStart`.
- `EFlatMode`: `FM_Free`, `FM_Delete`, `FM_Fixed`, `FM_Attached`, `FM_Hold`, `FM_Suspend`, `FM_HandleHuman`,
  `FM_HandleSosed`, `FM_Inventory`, `FM_None` (looks like the state of a movable item: who holds it, where it is).
- `EMantrapHost`: `MH_Sosed`, `MH_Human` (a trap can belong to either side).
- Animation clips of the neighbour: bath (in/out/water on-off), bed (in/out, look under bed start/found/not found),
  TV (start, watch main, watch random), wash floor, wash hands, water flowers, training, counting, choke, trap,
  fall (walk/run), door push, open door inward, open double door outward, look around, sit down, stand up, jump.
- The animation blueprint only does locomotion (idle/walk/run blend by speed) and head look-at; the rest of the
  clips are played from native code.

## Guesses (to be checked by watching the original game)
- The neighbour walks a graph of points of the types above; `Important` points are where he does activities,
  `Room` points are patrol stops, `Ambush` points are hiding spots, `Barricade` points are blocked passages.
- Activities map to the clips (bath, bed, TV, floors, flowers, training).
