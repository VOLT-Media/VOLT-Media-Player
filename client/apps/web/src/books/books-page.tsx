import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useParams } from "react-router-dom";
import { msg, t } from "@volt/web-foundation";
import { BrowseShelf } from "../browse";
import { isTelevision } from "../device";
import { BrowseSkeleton } from "../loading";
import { usePageTitle } from "../page-title";
import { useBooksApi, type Book, type BooksApi, type OpenedBook } from "./api";
import { AudiobookControls, useAudiobookPlayer } from "./audiobook-player";
import { BookCover } from "./cover";
import { bookRoute, clock, hours, readerRoute } from "./place";
import "./books.css";

const ORDERS = {
  title: [msg("Title"), (book: Book) => book.title],
  author: [msg("Author"), (book: Book) => book.author || "\uffff"],
  series: [msg("Series##books in order"), (book: Book) => book.series ? `${book.series} ${(book.seriesPosition ?? "").padStart(6, "0")}` : "\uffff"],
} as const;
type Order = keyof typeof ORDERS;
type Kind = "all" | "audio" | "text";

/** Reading needs a page and a hand on it; televisions play audiobooks. */
const onTelevision = () => isTelevision(navigator.userAgent);
const usable = (books: Book[]) => onTelevision() ? books.filter(book => book.format === "AUDIO") : books;

function percent(book: Book) {
  const { progress } = book;
  if (!progress) return null;
  return progress.finished ? t("Finished") : `${Math.max(1, Math.round(progress.fraction * 100))}%`;
}

function BookCard({ book, primary = false }: { book: Book; primary?: boolean }) {
  const { progress } = book;
  return <Link className="book-card" to={bookRoute(book.id)} data-tv-primary={primary || undefined}>
    <span className="book-front"><BookCover book={book} />
      {progress && !progress.finished && <span className="book-bar"><i style={{ width: `${progress.fraction * 100}%` }} /></span>}</span>
    <strong>{book.title}</strong><small>{book.author || "\u00a0"}</small>
    <small>{[book.format === "AUDIO" ? t("Audiobook") : t("Book"), percent(book)].filter(Boolean).join(" · ")}</small>
  </Link>;
}

export function BooksPage({ accessToken, revision, canManage }: { accessToken: string | null; revision: number; canManage: boolean }) {
  const api = useBooksApi(accessToken);
  const [books, setBooks] = useState<Book[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [retry, setRetry] = useState(0);
  const [kind, setKind] = useState<Kind>("all");
  const [order, setOrder] = useState<Order>("title");
  const [search, setSearch] = useState("");
  const television = onTelevision();
  useEffect(() => {
    let active = true;
    api.list().then(list => { if (active) { setBooks(usable(list)); setFailed(false); } }).catch(() => { if (active) setFailed(true); });
    return () => { active = false; };
  }, [api, revision, retry]);
  const started = useMemo(() => (books ?? []).filter(book => book.progress && !book.progress.finished)
    .sort((a, b) => b.progress!.updatedAtMs - a.progress!.updatedAtMs), [books]);
  const found = useMemo(() => {
    const words = search.toLocaleLowerCase().split(/\s+/).filter(Boolean);
    const value = ORDERS[order][1];
    return (books ?? [])
      .filter(book => kind === "all" || (book.format === "AUDIO") === (kind === "audio"))
      .filter(book => { const text = [book.title, book.author, book.narrator, book.series].join(" ").toLocaleLowerCase(); return words.every(word => text.includes(word)); })
      .sort((a, b) => value(a).localeCompare(value(b), undefined, { numeric: true }) || a.title.localeCompare(b.title));
  }, [books, kind, order, search]);
  const both = books?.some(book => book.format === "AUDIO") && books.some(book => book.format !== "AUDIO");

  return <section className="books-page">
    <h1>{t("Books")}</h1>
    {failed && <p role="alert">{t("Your books couldn’t load.")} <button className="text-button" onClick={() => setRetry(value => value + 1)}>{t("Try again")}</button></p>}
    {!books && !failed && <BrowseSkeleton label={t("Loading books")} />}
    {books?.length === 0 && <div className="empty-note"><h2>{television ? t("No audiobooks yet") : t("No books yet")}</h2>
      <p>{television ? t("Audiobooks play here. Open other books on a phone or computer.") : t("Books and audiobooks appear here after your server scans a books folder.")}</p>
      {canManage && !television && <a className="secondary-button" href="/admin/library">{t("Manage libraries")}</a>}</div>}
    {!!books?.length && <>
      {!search && started.length > 0 && <BrowseShelf title={t("Continue")}>{started.slice(0, 20).map((book, index) => <BookCard key={book.id} book={book} primary={!index} />)}</BrowseShelf>}
      <div className="library-filters books-filters" role="group" aria-label={t("Choose books")}>
        {both && ([["all", t("All")], ["audio", t("Audiobooks")], ["text", t("Books")]] as const).map(([value, label]) =>
          <button key={value} aria-pressed={kind === value} onClick={() => setKind(value)}>{label}</button>)}
        {!television && <input type="search" aria-label={t("Search books")} placeholder={t("Title, author or series")} value={search} onChange={event => setSearch(event.target.value)} />}
        <label className="books-order">{t("Sort by")} <select value={order} onChange={event => setOrder(event.target.value as Order)}>
          {Object.entries(ORDERS).map(([value, [label]]) => <option key={value} value={value}>{t(label)}</option>)}</select></label>
      </div>
      {found.length ? <div className="book-grid">{found.map((book, index) => <BookCard key={book.id} book={book} primary={!index && !started.length} />)}</div>
        : <div className="empty-note"><p>{t("No books match.")}</p></div>}
    </>}
  </section>;
}

/** Books and audiobooks in progress, for Home. */
export function StartedBooks({ accessToken, revision }: { accessToken: string | null; revision: number }) {
  const api = useBooksApi(accessToken);
  const [books, setBooks] = useState<Book[]>([]);
  useEffect(() => {
    let active = true;
    // Home is complete without this row, so a failure stays silent.
    api.started().then(list => { if (active) setBooks(usable(list).slice(0, 20)); }).catch(() => {});
    return () => { active = false; };
  }, [api, revision]);
  if (!books.length) return null;
  return <div className="home-books"><BrowseShelf title={onTelevision() ? t("Continue listening") : t("Continue reading and listening")}>
    {books.map(book => <BookCard key={book.id} book={book} />)}</BrowseShelf></div>;
}

function useOpenedBook(api: BooksApi, id: string, saves: number) {
  const [opened, setOpened] = useState<OpenedBook | null>(null);
  const [failed, setFailed] = useState(false);
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let active = true;
    setFailed(false);
    api.open(id).then(book => { if (active) setOpened(book); }).catch(() => { if (active) setFailed(true); });
    return () => { active = false; };
  }, [api, id, retry, saves]);
  return { opened: opened?.book.id === id ? opened : null, failed, reload: () => setRetry(value => value + 1) };
}

export function BookPage({ accessToken }: { accessToken: string | null }) {
  const { bookId = "" } = useParams();
  const api = useBooksApi(accessToken);
  const player = useAudiobookPlayer();
  const { opened, failed, reload } = useOpenedBook(api, bookId, player.saves);
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState("");
  const page = useRef<HTMLElement>(null);
  usePageTitle(opened?.book.title ?? t("Books"));
  if (failed) return <section className="book-page"><p role="alert">{t("This book couldn’t open. It may have been moved or removed.")} <button className="text-button" onClick={reload}>{t("Try again")}</button></p>
    <Link to="/player/books">{t("All books")}</Link></section>;
  if (!opened) return <BrowseSkeleton label={t("Loading book")} />;

  const { book, chapters, contents } = opened;
  const audio = book.format === "AUDIO";
  const loaded = player.opened?.book.id === book.id;
  const readable = audio || !onTelevision();
  const { progress } = book;
  const begun = progress && !progress.finished;
  async function change(action: () => Promise<unknown>) {
    setError("");
    try { if (loaded) await player.stop(); await action(); reload(); }
    catch { setError(t("That could not be saved. Check the connection and try again.")); }
  }
  async function listen(part?: number, startMs = 0) {
    setStarting(true);
    await player.play(book.id, part === undefined ? undefined : { part, seconds: startMs / 1000 });
    setStarting(false);
    // The Listen button gives way to the controls, so a remote or keyboard carries on there.
    requestAnimationFrame(() => page.current?.querySelector<HTMLElement>(".book-controls .mt-play")?.focus({ preventScroll: true }));
  }
  const facts = [book.series && (book.seriesPosition ? t("{series}, book {number}", { series: book.series, number: book.seriesPosition }) : book.series), book.year,
    audio && book.durationMs ? hours(book.durationMs) : null, audio ? t("Audiobook") : { EPUB: "EPUB", PDF: "PDF", COMIC: t("Comic") }[book.format as "EPUB" | "PDF" | "COMIC"]].filter(Boolean);
  return <section className="book-page" ref={page}>
    <header><BookCover book={book} /><div>
      <h1>{book.title}</h1>
      {book.author && <p className="book-author">{book.author}</p>}
      {book.narrator && <p>{t("Read by {name}", { name: book.narrator })}</p>}
      <p className="book-facts">{facts.join(" · ")}</p>
      <div className="book-actions">
        {!readable ? <p>{t("Open this book on a phone or computer to read it.")}</p>
          : audio ? !loaded && <button className="primary-button" data-tv-primary disabled={starting} onClick={() => void listen()}>{starting ? t("Opening…") : begun ? t("Continue · {progress}", { progress: percent(book) }) : t("Listen")}</button>
          : <Link className="primary-button" to={readerRoute(book.id)}>{begun ? t("Continue · {progress}", { progress: percent(book) }) : t("Read##button")}</Link>}
        {readable && progress && <button className="secondary-button" onClick={() => void change(() => api.forget(book.id))}>{t("Clear progress")}</button>}
        {readable && !progress?.finished && <button className="secondary-button" onClick={() => void change(() => api.save(book.id, { locator: "", fraction: 1, finished: true, speed: progress?.speed }))}>{t("Mark as finished")}</button>}
      </div>
      {progress?.finished && !loaded && <p className="book-facts">{t("Finished")}</p>}
      {(error || !loaded && player.error) && <p role="alert">{error || player.error}</p>}
    </div></header>
    {loaded && <AudiobookControls />}
    {book.description && <p className="book-description">{book.description}</p>}
    {audio && chapters.length > 1 && <section aria-label={t("Chapters")}><h2>{t("Chapters")}</h2><ol className="book-chapters">{chapters.map((chapter, index) => {
      const next = chapters[index + 1], length = next?.part === chapter.part ? next.startMs - chapter.startMs : (opened.parts[chapter.part].durationMs ?? 0) - chapter.startMs;
      const playing = loaded && player.chapter === index;
      return <li key={index}><button aria-current={playing || undefined} onClick={() => loaded ? player.goToChapter(index) : void listen(chapter.part, chapter.startMs)}>
        <span>{index + 1}</span><strong>{chapter.title}</strong>{length > 0 && <time>{clock(length / 1000)}</time>}</button></li>;
    })}</ol></section>}
    {!audio && readable && contents.length > 0 && <section aria-label={t("Contents")}><h2>{t("Contents")}</h2><ol className="book-chapters">{contents.map((entry, index) =>
      <li key={index} style={{ paddingInlineStart: `${entry.depth * 1.2}rem` }}><Link to={readerRoute(book.id)} state={{ contents: index }}><strong>{entry.title}</strong></Link></li>)}</ol></section>}
  </section>;
}
