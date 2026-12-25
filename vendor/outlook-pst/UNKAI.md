# Patched copy of `outlook-pst`

Source: <https://github.com/microsoft/outlook-pst-rs>, `crates/pst` at
commit `c27b280` (after release 1.2.0), MIT licence, see `LICENSE`.

We keep a copy because release 1.2.0 fails on mails without recipients
or attachments and on mails attached to other mails. Go back to the
crates.io release once it contains the changes below.

## Changes

1. Upstream pull requests, open when this copy was made: #88, #89, #94
   and #101.
2. `Message::open_attachment`, so callers can read attachments without
   knowing if the file is ANSI or Unicode.
3. Examples and their dependencies removed. The two `.pst` files in
   `examples/` are upstream's and serve as test data.
4. Unicode `.ost` files, read-only. Files from before Outlook 2013 only differ
   in the header. Later ones (`Layout::Ost4k`) have 4 KB pages, larger
   and optionally compressed blocks, and heap IDs with a 14-bit index.
   MS-PST doesn't cover this, the layout comes from libpff's
   documentation and was checked against a file made by Outlook. Blocks
   that are both compressed and encoded are decompressed first, as in
   libpff, but we had no such file to test with. Adds the dependency
   `flate2`.
5. Damaged or hostile files can't crash the app. A stack overflow and a
   failed allocation end the process, so `catch_unwind` around the
   parser doesn't help. Trees whose pages or blocks contain themselves
   are an error (levels have to go down, no block twice in a data
   tree), and lengths from the file only reserve memory once the data
   is there (`read_vec`).

Open files with `UnicodePstFile::read_from` or `AnsiPstFile::read_from`.
`open` and `open_store` also request write access to the user's file.
