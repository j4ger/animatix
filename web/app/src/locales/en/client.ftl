web-client-line = Line { $line }
web-client-missing-cues = Scroll sync paused. Missing time anchors are { $cues }.
web-client-playback = { $title } playback

web-client-diagnostics-clear = No issues
web-client-diagnostics-unchecked = Not checked
web-client-diagnostics-checking = Checking…
web-client-editor-preview-retained = Not built: the preview is showing the last successful build.
web-client-diagnostic-error = Error
web-client-diagnostic-warning = Warning
web-client-diagnostic-info = Info
web-client-diagnostic-hint = Hint
web-client-diagnostic-parse = Parse
web-client-diagnostic-build = Build
web-client-diagnostic-render = Render
web-client-previous-declaration = Previous declaration
web-client-diagnostic-line-col = Line { $line }:{ $column }
web-client-diagnostic-count-error =
    { $count ->
       [one] { $count } error
      *[other] { $count } errors
    }
web-client-diagnostic-count-warning =
    { $count ->
       [one] { $count } warning
      *[other] { $count } warnings
    }
web-client-diagnostic-count-info =
    { $count ->
       [one] { $count } note
      *[other] { $count } notes
    }
web-client-diagnostic-count-hint =
    { $count ->
       [one] { $count } hint
      *[other] { $count } hints
    }

web-client-export-current = Download source (.amx)
web-client-export-project = Download project (.zip)
web-client-export-unverified = Project ZIP is available after the source and its imports are checked. The source can be downloaded now.
web-client-export-unsupported = Project ZIP is unavailable with this version of the player.
web-client-export-packing = Packaging project…
web-client-export-too-large = This project exceeds the ZIP download limit (256 files or 64 MiB).
web-client-export-unavailable = Could not download a required file: { $file }. No partial ZIP was created.
web-client-export-nonportable = This dependency cannot be moved into a portable project: { $file }.
web-client-export-failed = Could not package all dependencies. You can still download the source.
web-client-export-file-list = Files to keep with the scene ({ $count })
web-client-export-downloaded = Download started: { $filename }
