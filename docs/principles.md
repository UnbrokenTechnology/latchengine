# What game makers can count on

A small game should feel good and run smoothly with its starting settings. Adding a light, a room or another player should never require learning how to optimize an engine.
Ease of use matters as much as speed.

## Questions for each pull request

- **Can someone try it?** Ship a small example for each system. Run it from a clean checkout using public APIs and no tuning.
- **Who decides?** Give every setting a working default. Derive sizes, ranges and work splits from the content and device. Check the limits of overrides.
- **Does it feel good?** Map common controls automatically. Enable coyote time and jump buffering by default. Accept a jump just after leaving an edge and remember a press just before landing. Test both boundaries and ensure one press gives one jump.
- **Does it work in combination?** Check collisions with gravity, sleeping and waking together. Adding a color or label must never change a contact.
- **What happens under load?** Report typical and slow frame and tick times and peak memory on a named device. Try a crowded scene. Skip invisible work, lower visual cost automatically and restore quality when there is room. If a budget still fails, show what cost too much and what Latch already adjusted.
- **Does the same game still happen?** Keep simulation steps at 16 ms. Replay inputs across worker counts and after restoring state. Never drop inputs or contacts to save time.
- **Can friends play together?** Reuse local rules online. Test delayed packets, loss and reconnects. Give local presses prompt feedback. Replaying a tick must never double a sound or reward.

Link the example, show the relevant checks and name any work the game maker still has to do.
