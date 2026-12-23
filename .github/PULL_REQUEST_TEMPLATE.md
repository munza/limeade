<!-- Title: type(scope): what it does, e.g. fix(engine): find Colima in a custom folder. One change per PR. See CONTRIBUTING.md. -->

Closes #

## Summary

<!-- What changed and why. Call out anything non-obvious in the diff. -->

## Evidence

<!-- Before and after. A visual change needs pictures; otherwise, the test that failed before and passes after. -->

- **Before:**
- **After:**

**Not checked:** <!-- For example: not tried with a real Colima. -->

## Risk

<!-- What breaks if this is wrong? Say so if it touches removing things, volumes, profiles, or files that Limeade writes. -->

## AI usage

<!-- Which tool, and what it did: wrote the code, wrote the tests, helped debug, or none. Any answer is fine; see CODE_OF_CONDUCT.md. -->

## Checklist

- [ ] `just gate` passes
- [ ] `just live` and `just live-write` pass, or the change doesn't touch how `engine` talks to Docker
- [ ] The docs match the change
- [ ] I read my own diff top to bottom
