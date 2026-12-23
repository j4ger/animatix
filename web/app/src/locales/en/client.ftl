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
web-client-export-fix-errors = Fix build errors before exporting the project ZIP
web-client-export-checking = Checking source and imports…

web-client-stage-gpu-title = Live preview unavailable
web-client-stage-gpu-hint = You can keep editing the AMX source, inspect diagnostics, and export your project.
web-client-stage-compile-title = Scene could not load
web-client-player-loading-runtime = Loading player engine…
web-client-player-loading-scene = Preparing scene…
web-client-player-loading-fonts = Loading fonts…
web-client-player-loading-gpu = Initializing graphics…

web-dialog-cancel = Cancel
web-dialog-ok = OK
web-dialog-confirm-reset-title = Restore original source
web-dialog-confirm-reset = Restore
web-dialog-confirm-switch-title = Replace unsaved edits
web-dialog-confirm-switch = Switch scene
web-dialog-confirm-leave-title = Leave Playground
web-dialog-confirm-leave = Leave page
web-dialog-alert-title = Could not switch language
web-client-source-http-error = Source HTTP { $status }
web-client-source-timeout = Source loading timed out. Please retry.
web-client-export-zip-failed = Could not create project ZIP{ $detail }. Please retry.
