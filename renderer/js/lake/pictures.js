// The app's own copies of the scene's pictures. Each address is written out in full, so that a bundler finds the files.
const at = (url) => url.href;

export const OWN = {
  sky: at(new URL('./pictures/sky.webp', import.meta.url)),
  moon: at(new URL('./pictures/moon.webp', import.meta.url)),
  'aurora-1': at(new URL('./pictures/aurora-1.webp', import.meta.url)),
  'aurora-2': at(new URL('./pictures/aurora-2.webp', import.meta.url)),
  'aurora-3': at(new URL('./pictures/aurora-3.webp', import.meta.url)),
  'clouds-high': at(new URL('./pictures/clouds-high.webp', import.meta.url)),
  'shore-left': at(new URL('./pictures/shore-left.webp', import.meta.url)),
  'shore-right': at(new URL('./pictures/shore-right.webp', import.meta.url)),
  'path-1': at(new URL('./pictures/path-1.webp', import.meta.url)),
  'path-2': at(new URL('./pictures/path-2.webp', import.meta.url)),
  'path-3': at(new URL('./pictures/path-3.webp', import.meta.url)),
  'lilies-left': at(new URL('./pictures/lilies-left.webp', import.meta.url)),
  'lilies-right': at(new URL('./pictures/lilies-right.webp', import.meta.url)),
  branch: at(new URL('./pictures/branch.webp', import.meta.url)),
  'petal-1': at(new URL('./pictures/petal-1.webp', import.meta.url)),
  'petal-2': at(new URL('./pictures/petal-2.webp', import.meta.url)),
  'petal-3': at(new URL('./pictures/petal-3.webp', import.meta.url)),
};
