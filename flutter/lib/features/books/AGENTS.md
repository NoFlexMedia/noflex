# Books

`features/books/` is ebooks and audiobooks: their title pages (`book_page.dart`, drawn by `WorkDetailScreen` for `BOOK` and `AUDIO_BOOK`), the series page, the shelf, the reader and the audiobook player. The web's `$lib/books.ts`, `lib/reader/` and `$lib/audiobook.svelte.ts` are the reference; `books.dart` ports the first.

- **`PlaybackService.playWork` hands books over**: an ebook to `openReader`, an audiobook to `AudiobookService.play`. Cards, menus and Home call `playWork` as for anything else.
- **The shelf's orders and groupings are the server's** (`works(sort: AUTHOR_ASC | SERIES_ASC)`, `bookGroups`), read a page at a time; never sort or group books on the device.
- Book files come only from the server (`MediaFile.fileUrl`, six hours, read with `BookFiles` and never from the cache) or from a download. A download is queued from `deviceDownload` (`DownloadsService.keepBook`), whose URL lasts the week a transfer may wait for Wi-Fi, never from `fileUrl`. Downloads keep the file as stored (`WantedFile.extension`); an audiobook's part lengths and chapters sit beside its parts (`OfflineBook`), so it plays offline.

## Reader

- **A place is `reportReadingProgress`**, in the web reader's terms: an EPUB CFI (`epubcfi(/6/N[idref]!/4/…:offset)`, steps from the body, offsets into the text node as written) or `page:N` from 1, and a fraction that is exactly 1 on the last page. A locator another format wrote falls back to the fraction. This device keeps its own copy and opens on whichever is newer.
- **EPUBs are laid out here, not in a web view** (`reader/epub.dart`, `reader/epub_view.dart`): chapters become blocks that remember their text nodes, and `paginate` measures them with the painter that draws them, cutting a paragraph at a line. Never let the measured and drawn text differ (scaler, style, width), or lines fall off a page.
- A book's CSS reaches the reader only as `StyleSheet` reads it: tag and class rules for hiding, alignment, italics and bold.
- Every format is a `BookView` (`reader/reader_types.dart`); add one as another view. Settings are per device (`ReaderPrefs`).
- **A page of text clears the display's cutout, never the system bars** (`readerPageInsets`, `reader/reader_insets.dart`): Android's `viewPadding` changes as the bars come and go with the chrome, and laying out to it would move the words at every tap. The chrome clears both (`readerChromeInsets`); a PDF's or comic's page fills the screen.
- **A wide window shows two pages** where `ReaderSettings.spreadFits` says, with the web's thresholds: an EPUB is laid out at half the window's width, a fixed page shows the cover alone and then even pages with the odd one after.
- **A search's match is painted behind its words** (`_Marks` in `epub_view.dart`, from the slice's own painter), never by restyling its span: a split span can shape differently from the one measured. A hit's target is `search:…`, which `goTo` takes and marks until `clearSearch`.

## Audiobook player

- **One media_kit `Player` without a picture plays the parts as one queue** (`audiobook_engine.dart`); chapters, seeks and reports are whole-book positions mapped onto parts (`timeline`, `locate`). A seek into another part reopens the queue there, as mpv can't seek into a file it hasn't opened.
- **One playback at a time is `PlaybackFocus`** (`services/playback_focus.dart`): a book and a video each claim it as they start playing, which pauses the other (a video in the mini player or picture-in-picture stays, paused), and the claim takes the OS's audio focus through audio_session, so calls, other apps and unplugged headphones pause whichever plays. Never pause one from the other directly.
- **A book's speed is the viewer's on the server** (`setPlaybackSpeed`, `userData.playbackSpeed`, else `playbackPreferences.audiobookSpeed`), read fresh as it starts. Speed and the sleep timer are tuned with `NfStepSelector` on `listening.dart`'s rules, a port of `lib/ts/listening.ts`.
- A pause wins over a part still opening (`_wanted`): reopening the queue plays only if the book is meant to be playing.
- **The bar and the full view are one surface** (`audiobook_expansion.dart`): `AudiobookExpansion.progress` runs from the bar (0) to the full view (1), so dragging the bar up and the view down are the same transition, settling by `PullAway`'s numbers. While the bar is dragged it's an overlay entry, since pushing a route cancels the pointers on screen; the route that handles Back takes over on release. Dragging the bar down puts the book away, with Undo.
- A book playing follows its edition's chapters through `editionChapters`, so an administrator's edit shows at once; nothing polls for them.
- The lock screen, notification and media keys show a book through `AudiobookSessionSource`, attached to the app's one `AppMediaSession` (`services/media_session.dart`, shared with music) as the book starts. Android needs `MainActivity` to stay an `AudioServiceActivity` and the service and receiver in the manifest.
