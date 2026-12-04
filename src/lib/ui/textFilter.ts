/** Items whose text contains the query, ignoring case and surrounding spaces. An empty query keeps every item. */
export function filterByText<T>(items: readonly T[], query: string, text: (item: T) => string): readonly T[] {
  const term = query.trim().toLowerCase()
  return term ? items.filter(item => text(item).toLowerCase().includes(term)) : items
}
