# Architecture

Rust application and worker owners coordinate SQLite library, settings, queues and Slint presentation.
Decoder providers select from source facts before output; processing keeps precision and gain provenance; WASAPI owners control output, clocks and endpoint lifecycle.
Native optional FFmpeg is admitted by an exact compiled host graph.
See src/, crates/ and native/optional-ffmpeg/ for actual implementation and the domain pages for ownership fences.

SQL stays on its worker; file, image and decode work stay off UI and render callbacks.
Data and command transfers use bounded admission and identity stamps.
Cancellation is a request, not completion; retain original resources until actual I/O completion and owner retirement/join.
Do not infer a durable commit, output acknowledgment or Applied state from an intent.
