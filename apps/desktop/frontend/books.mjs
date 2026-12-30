/** Whether the project has several books. One alone is never named on screen. */
export const isSaga = project => (project?.books?.length ?? 0) > 1;

/** The name of a chapter's file, without the folder of its book. */
export const shortName = file => file.slice(file.lastIndexOf("/") + 1);

/** The chapters of one book, or all of them in a project with a single book. */
export const chaptersOf = (project, book) => (project?.chapters ?? [])
  .filter(chapter => !project.books?.length || chapter.book === book);

/** The book of the open chapter, else the one picked in the menu, else the first. */
export function openBook(project, document, picked) {
  if (!project?.books?.length) return null;
  const book = project.chapters.find(chapter => chapter.document_id === document)?.book;
  return book ?? (project.books.some(({ id }) => id === picked) ? picked : project.books[0].id);
}

/** The book a chapter's file belongs to, or null in a project with a single book. */
export function bookOf(project, file) {
  const chapter = isSaga(project) && project.chapters.find(item => item.file_name === file);
  return chapter && project.books.find(({ id }) => id === chapter.book) || null;
}

/** The books in the order of the story, which can differ from the reading order. */
export const storyBooks = project => isSaga(project) ? project.books.toSorted((a, b) => a.story_place - b.story_place) : [];

/** A chapter's title after the title of its book, for lists that cover the whole saga. */
export function placeTitle(project, file, title) {
  const book = bookOf(project, file);
  return book ? `${book.title} · ${title(file)}` : title(file);
}
