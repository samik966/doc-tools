// Hash routes (#/merge-pdf) work on any static host, GitHub Pages included, with no server rewrites.

export const homeHref = '#/';

/** Hash route of a tool. */
export const toolHref = (id: string) => `#/${id}`;

/** The route in a location hash: "" for home, otherwise a tool id. */
export const parseHash = (hash: string) => hash.replace(/^#\/?/, '');
