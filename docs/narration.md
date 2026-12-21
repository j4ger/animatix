# Audition and retake chapter narration

Animatix's narration pipeline is implemented natively in Rust (`crates/animatix-narration`) and shared by both the native workbench (`animatix-gui`) and the command-line tool (`animatix narration`), with no embedded Python runtime required.

## Record and generate in the native workbench

In Write, choose **Only script**, then open **Voiceover…** for a paragraph. Press **Record** and **Stop** to capture microphone audio, or use the quick provider/voice/rate controls to synthesize a take directly. The workbench keeps the original audio, aligns it when needed, and updates the scene in a single undoable edit. **More** contains audio import, voice generation, and **Voice & alignment settings…**.

### Voice & alignment settings (`animatix.toml`)

Global TTS provider and speech alignment settings live in the `[narration]` section of `animatix.toml` (auto-discovered via `--config <PATH>` > upward walk from the input file directory > `<OS config dir>/animatix/animatix.toml`). Secrets are referenced via `env:VAR_NAME` and are never written into `.amx` or `.amxn` project files.

Supported TTS providers:

- **Edge TTS** (default): Built-in WebSocket client with native word timestamps.
- **OpenAI-compatible HTTP**: Any `/v1/audio/speech` server (OpenAI, DashScope, local `kokoro-fastapi`, local `Qwen3-TTS` / `CosyVoice` HTTP servers).
- **ElevenLabs**: `/v1/text-to-speech/{voice_id}/with-timestamps` with native word timestamps.
- **Local ONNX**: Offline ONNX TTS (when built with `--features local-onnx`).
- **Custom Command**: Any external executable implementing the stdin JSON protocol.

Supported speech aligners (used for microphone recordings, imported audio without a sidecar `.speech.json`, and TTS providers that do not emit native word timestamps):

- **Whisper API**: OpenAI-compatible `/v1/audio/transcriptions` (`timestamp_granularities[]=word`).
- **Local ONNX**: Offline SenseVoice / Paraformer ONNX aligner (when built with `--features local-onnx`).
- **Custom Command**: External command aligner receiving stdin JSON.

When the selected TTS provider does not emit native word timestamps and no aligner is configured, the Voiceover panel shows an alignment status indicator pointing to **Voice & alignment settings…**. For imported audio, the workbench can also read an existing word-timed sidecar such as `clip.speech.json` beside `clip.wav`.

The workbench keeps recordings beside the source in a same-named `.amxn` file backed by redb. Opening an earlier SQLite `.amxn` shows a history error and leaves the file intact. Expand a paragraph's history to hear earlier reads and see the script as it was recorded. Recordings are saved as they are captured, so completed audio blocks can be recovered after an interruption. Use the normal scene save to keep changes to the active voiceover. **Save As** copies the recording history and brings along the current generated narration when saving to another folder. The workbench then rebuilds using the new path. Other relative imports and assets must be available from the destination; export waits for that build to succeed.

Generated audio and its matching `.speech.json` are under `narration/` beside the source, with the scene name and a content suffix in both filenames. The transcript carries subtitle intervals, word timings, and cues for the scene's animations. New automatic subtitles are centered horizontally at 85% of the logical canvas height. Existing caption positions are kept.

If you edit a recorded paragraph, Write and Review show when the previous voiceover is still in use. Export lists affected paragraphs before starting. Choose **Export Draft** to continue with the current scene and its existing assets. Still images warn when the selected frame includes previous subtitles. Unresolved narration timing bindings must be fixed before exporting.

To share a runnable scene, copy the `.amx` and the assets it references, including both narration files. Include the `.amxn` to share the editing history. It can be copied as a single file after closing the editor.

## Command-line chapter tools

Use `animatix narration` to list voices, audition candidates for a sentence, assemble chapter audio and a word-timed transcript, and retake individual sentences. The default provider uses Edge TTS natively over WebSocket; install FFmpeg if your provider returns compressed audio (such as MP3 or Opus) that needs decoding to 24 kHz mono 16-bit PCM.

```bash
animatix narration voices --filter en-US
```

## Write and build a chapter

Give each sentence an ID so the pipeline can reuse its cached take when other sentences change. Set a default voice and rate for the chapter, then override them on individual sentences as needed. `pause_after` optionally adds silence in seconds after the sentence audio.

```json
{
  "voice": "en-US-AndrewMultilingualNeural",
  "rate": "+0%",
  "sentences": [
    {
      "id": "opening",
      "text": "Welcome to Animatix.",
      "pause_after": 0.2,
      "markers": { "welcome": "Welcome" }
    },
    {
      "id": "timing",
      "text": "Watch the caption follow the words.",
      "markers": { "caption": "caption", "second_the": { "word": "the", "occurrence": 2 } }
    }
  ]
}
```

A marker resolves to the start of a spoken word in its sentence. Use a string for the first occurrence or a `word` and one-based `occurrence` to select a repeated word. A marker name must be unique across the chapter. A build fails if the selected word is missing from the take's timings.

```bash
# Single manifest (or pass a directory / omit INPUT to batch-build chapters/)
animatix narration build chapter.json -o media/chapter
```

This writes `media/chapter.wav` and `media/chapter.speech.json`. Bind them to the same `Audio` actor so captions and keyframes follow the chapter.

```animatix
voice: Audio, source: "media/chapter.wav", transcript: "media/chapter.speech.json"
captions: Captions, source: "voice", caption_mode: karaoke

#voice@caption
  fade_in(target: captions, duration: 0.1s)
```

Cached takes and locks are stored in your OS cache directory (`<cache_dir>/narration-takes` and `<cache_dir>/narration-locks`, overridable via `ANIMATIX_CACHE_DIR`) so project source trees stay clean. The pipeline verifies cached audio and word timings before reusing a take. A regular build can regenerate missing takes and reorder sentences. If a later sentence fails, the next build can reuse earlier validated takes.

If a bound transcript is missing when Studio builds the scene, restore it at the path in `transcript:`. Studio retries without reopening the document or discarding unsaved source edits.

## Correct an external transcript and export subtitles

Point a `Captions` actor at Whisper JSON, speech JSON, SRT, or VTT. The CLI can normalize external recognition output and apply corrections before you build the scene.

```bash
animatix narration normalize whisper.json --edits edits.json -o voice.speech.json
animatix render scene.amx --track captions -o voice.vtt
animatix render scene.amx -o voice.m4a
```

The optional edits JSON is a list of edits keyed by segment `id`. Each entry can replace `text`, `start_s`, and `end_s`. A `words` list selects words by zero-based `index` and can replace their time bounds. When changing a word's spelling, supply the corrected segment text as well.

```json
[{"id": 7, "text": "The result", "words": [{"index": 1, "word": "result", "start_s": 1.4}]}]
```

The `.srt` or `.vtt` suffix selects the export format. Export reads logical cues on the scene or composition clock, including audio offsets, trims, and scene offsets. `--track` selects a Captions actor by label. On-screen captions can additionally use `caption_pause` as a duration literal (e.g., `500ms` or `0.5s`), `caption_outline` and `caption_outline_width`, `caption_shadow` and `caption_shadow_color`, or `word_backdrop_color` for the active word.

## Choose a read and retake one sentence

Pass `--sentence <ID>` and one or more `VOICE@RATE` (or bare `VOICE`) candidates. Choose a new output directory for each audition, or pass `--force` to overwrite an existing audition directory after synthesis succeeds. Play `comparison.wav` to hear the candidates in command-line order, with a half-second gap between reads. The numbered candidate WAVs support individual playback.

```bash
animatix narration audition chapter.json --sentence opening -o reads/opening \
  en-US-AndrewMultilingualNeural@+0% \
  en-US-AvaMultilingualNeural@-12%
```

Apply the second candidate directly without re-synthesizing (pass `--update-manifest` to also write the chosen `voice` and `rate` back into `chapter.json` for future builds):

```bash
animatix narration retake chapter.json --sentence opening -o media/chapter \
  --from-audition reads/opening --candidate 2 --update-manifest
```

To synthesize a fresh take after an edit, omit `--from-audition` and `--candidate`. Retake requires the last build's sentence order and reusable takes for the other sentences. It updates the word and caption timings and reports each affected named marker's previous time, new time, and delta in seconds. Added or removed markers have a missing time shown as `null`.

## Configure HTTP providers and local servers

You can configure OpenAI, DashScope, ElevenLabs, or local OpenAI-compatible TTS/ASR servers (such as `kokoro-fastapi`, `Qwen3-TTS`, or `CosyVoice` HTTP servers) either in `animatix.toml` (`[narration]`) or via CLI flags:

```toml
# ~/.config/animatix/animatix.toml (override directory with ANIMATIX_CONFIG_DIR)
[provider]
kind = "open-ai-compat"
base_url = "http://127.0.0.1:8880/v1"
api_key = "env:LOCAL_TTS_KEY" # leave empty "" for local servers without auth
model = "kokoro"

[aligner]
kind = "whisper-api"
base_url = "http://127.0.0.1:8881/v1"
api_key = ""
model = "whisper-large-v3"
language = "en"
```

Or override on the command line:

```bash
animatix narration build chapter.json -o media/chapter \
  --provider openai --model kokoro --aligner whisper-api
```

## Use a custom command provider

Pass `--provider command --provider-command <EXECUTABLE>` (and repeat `--provider-arg` for each argument) to integrate any local model or custom speech pipeline without modifying Animatix.

The executable reads one JSON object from standard input with `text`, `voice`, `rate`, `audio`, and `words` (two absolute output paths):

- At `audio`, write a WAV with the rendered sentence. Mono 24 kHz, 16-bit PCM works natively with pure Rust; other formats are converted via FFmpeg.
- At `words`, write a JSON array of word boundaries on the audio's time axis, such as `[{"word":"Welcome","start":0.1,"end":0.48}]`. Include trailing punctuation where appropriate. `confidence` is optional.

Supply the same provider arguments for `build`, `audition`, and `retake`. Change `--provider-revision` when the model, adapter, or voice reference changes so the next build refreshes affected cached takes.
