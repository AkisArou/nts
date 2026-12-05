const NO_IMPORTED_TASK = (null);
export { NO_IMPORTED_TASK };

export let publishedMutable: number | null = null;

export function updatePublished(n: number): void {
  publishedMutable = n;
}
