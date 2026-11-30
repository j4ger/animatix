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
