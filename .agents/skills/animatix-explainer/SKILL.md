---
name: animatix-explainer
description: Turn a topic or source into a complete page-first or narrated Animatix explainer, from main text through storyboard and scene handoff. Use for full explanation planning, not standalone AMX implementation.
metadata:
  version: "0.9.0"
---

# Animatix explainer

Own the planning gates only: define the viewer's question, approve the main copy, approve the storyboard, then hand scene cards to `animatix-scene`. Do not write production AMX or run scene tools here.

**Single-turn end-to-end override:** If the user explicitly asks for full end-to-end delivery in a single turn, complete your internal self-checks for Gates 1 and 2, proceed directly to `animatix-scene`, and mark Gate 1 and Gate 2 as `auto-proceeded (unapproved)` in the handoff and final summary.

## 1. Define the audience question
Decide privately what this viewer wants to understand or do, and how far the answer must go. For a title alone, choose one question. If meanings differ, name the exact concept in the definition, caption and formula.

## 2. Draft and approve the main copy
Write the page in reading order or narration in speaking order, with stable section or cue IDs. Each step supplies the link the viewer needs to the next. Give every term or symbol a clear referent and keep names consistent. Preserve requested derivations, conditions and uncertainty. Cut lines that announce the lesson or repeat an answer.

For narration, read only spoken lines aloud. Rewrite any line where a listener would have to guess what changed or how the result followed. Put explanatory words in the voice cue and the equation in a display cue.

**Gate 1:** explicit approval of the exact main text (unless overridden by a single-turn end-to-end request).

## 3. Storyboard and approve it
Map approved text to scene cards with `assets/scene-card.md`. For each beat, state what the viewer can now see or infer, and pair any verbal link with its visible evidence. Show cause before result; align compared features; hold one view while following one change. Use `references/internal-review.md` for fragile beats, shared state, timing or a disputed reading. Check that intermediate states cannot imply a premature or competing result.

**Gate 2:** separate storyboard approval before any AMX production (unless overridden by a single-turn end-to-end request).

## 4. Hand off to scene production
Send `animatix-scene` the approved cards (or `auto-proceeded (unapproved)` cards under the single-turn override), context, delivery constraints, style frame or art direction, and shared component ownership. Preserve the cards; report blockers instead of substituting a different story. Reopen the relevant gate when claims or beats change, then recheck dependent scenes.

For fragile inferences, run the First-look check in `references/internal-review.md`. If the runtime cannot spawn an isolated multimodal reviewer, report `blind review pass: skipped (no isolated multimodal reviewer)` instead of claiming a pass.
