// Module hooks that let UmaGluer's Vite-flavoured sources run under plain Node:
// `import url from './x.json?url'` becomes a module whose default export is the file's URL.

export async function resolve(specifier, context, next) {
  if (specifier.endsWith('?url')) {
    const target = new URL(specifier.slice(0, -'?url'.length), context.parentURL)
    return { url: `${target.href}?url`, shortCircuit: true }
  }
  return next(specifier, context)
}

export async function load(url, context, next) {
  if (url.endsWith('?url')) {
    const fileUrl = url.slice(0, -'?url'.length)
    return { format: 'module', source: `export default ${JSON.stringify(fileUrl)}`, shortCircuit: true }
  }
  return next(url, context)
}
