/**
 * Finds texts that the user can see and that don't come from
 * `messages/*.json` (#701).  Only `hardCodedTexts.test.ts` uses it.
 *
 * It reads the syntax tree of a file, not its lines, so a text that is
 * spread over several lines counts once.  Reported are:
 *   - text in the markup, also inside `{…}`
 *   - attributes and component props that are shown, see `SHOWN_ATTRIBUTES`
 *   - in code: texts given to a `SHOWN_NAMES` variable or property, to
 *     `confirm()` and the like, and to `new Error()`
 *   - anywhere in code: texts that look like a sentence
 *
 * A text that must stay as it is gets a comment on its line or on the
 * line before: `i18n-ignore: <reason>`.
 */

import { parse } from 'svelte/compiler'
import ts from 'typescript'

export interface HardCodedText {
  line: number
  text: string
}

const SHOWN_ATTRIBUTES =
  /^(title|placeholder|alt|label|text|message|hint|description|heading|subtitle|tooltip|aria-(label|description|roledescription|valuetext|placeholder)|\w+(Label|Title|Text|Placeholder|Hint|Message))$/

/** The end of a variable or property name, such as `loadError`. */
const SHOWN_NAMES =
  /(title|label|placeholder|message|msg|body|text|hint|description|tooltip|heading|subtitle|error|err|status|notice|toast|warning)$/i

const SHOWING_CALLS = /^(alert|confirm|ask|prompt|\w*(toast|notify|notification|showError|setError))$/i

/** The same in every language. */
const NAMES = new Set(['Unkai', 'Unkai Mail', 'Nextcloud', 'Nextcloud Talk', 'Talk', 'PGP', 'S/MIME', 'KB', 'MB', 'GB'])
/** Not a language at all: addresses, key files, lists of fonts, CSS classes. */
const TECHNICAL = /^(https?:\/\/\S+|\S+@\S+|-----BEGIN .*)$|(serif|monospace)$|[a-z]-[a-z]+-\d{2,3}\b/s

/** Stands for the part of a text that is only known at runtime. */
const GAP = '…'

const hasWord = (text: string) =>
  /\p{L}{2,}/u.test(text) && !NAMES.has(text.trim()) && !TECHNICAL.test(text.trim())
/** `Folder` or `no subject`, but not `folder` or `text/html`. */
const looksShown = (text: string) =>
  hasWord(text) && (/^\P{L}*\p{Lu}\p{Ll}/u.test(text) || /\p{L}{2,}\s+\p{L}|…\s+\p{L}{2,}/u.test(text))
/** `Failed to load`, but not `flex gap-2` or `Content-Type`. */
const looksLikeSentence = (text: string) =>
  hasWord(text) && /^[^\p{L}<]*\p{Lu}[\p{L}'’]*[,:]?\s+[\p{L}"'“(…]/u.test(text)

export function findHardCodedTexts(file: string, source: string): HardCodedText[] {
  const lines = source.split('\n')
  const found = new Map<number, HardCodedText>()
  const lineStarts = [0]
  for (let i = 0; i < source.length; i++) if (source[i] === '\n') lineStarts.push(i + 1)

  function lineOf(offset: number): number {
    let low = 0
    let high = lineStarts.length - 1
    while (low < high) {
      const middle = Math.ceil((low + high) / 2)
      if (lineStarts[middle] <= offset) low = middle
      else high = middle - 1
    }
    return low + 1
  }

  /** `offset` is where the text starts, without the space before it. */
  function report(offset: number, text: string) {
    const line = lineOf(offset)
    const ignored = [lines[line - 1], lines[line - 2]].some((l) => l?.includes('i18n-ignore:'))
    if (!ignored) found.set(offset, { line, text: text.replace(/\s+/g, ' ').trim() })
  }

  /** Look through code that starts at `base` in the file.  `shown` says
   *  whether the value of the code as a whole ends up on the screen. */
  function scanCode(code: string, base: number, shown?: (text: string) => boolean) {
    const tree = ts.createSourceFile('code.ts', code, ts.ScriptTarget.Latest, true)
    const at = (node: ts.Node) => base + node.getStart(tree)

    const textOf = (node: ts.Node): string | undefined => {
      if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return node.text
      if (ts.isTemplateExpression(node))
        return [node.head.text, ...node.templateSpans.map((s) => s.literal.text)].join(GAP)
      return undefined
    }

    /** Report the texts that `node` can have as its value. */
    const reportValue = (node: ts.Node | undefined, test: (text: string) => boolean): void => {
      if (!node) return
      const text = textOf(node)
      if (text !== undefined) {
        if (test(text)) report(at(node), text)
      } else if (ts.isConditionalExpression(node)) {
        reportValue(node.whenTrue, test)
        reportValue(node.whenFalse, test)
      } else if (
        ts.isParenthesizedExpression(node) ||
        ts.isAsExpression(node) ||
        ts.isSatisfiesExpression(node) ||
        ts.isNonNullExpression(node)
      ) {
        reportValue(node.expression, test)
      } else if (ts.isBinaryExpression(node)) {
        const operator = node.operatorToken.kind
        const either = [ts.SyntaxKind.BarBarToken, ts.SyntaxKind.QuestionQuestionToken, ts.SyntaxKind.PlusToken]
        if (either.includes(operator)) reportValue(node.left, test)
        if (either.includes(operator) || operator === ts.SyntaxKind.AmpersandAmpersandToken)
          reportValue(node.right, test)
      } else if (ts.isArrowFunction(node) && !ts.isBlock(node.body)) {
        reportValue(node.body, test)
      } else if (ts.isCallExpression(node) && node.expression.getText(tree) === '$state') {
        reportValue(node.arguments[0], test)
      }
    }

    const visit = (node: ts.Node): void => {
      // Types and imports are never shown, the console is for developers.
      if (ts.isTypeNode(node) || ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) return
      if (ts.isCallExpression(node)) {
        const callee = node.expression.getText(tree)
        if (callee.startsWith('console.')) return
        if (SHOWING_CALLS.test(callee.split('.').pop() ?? ''))
          for (const argument of node.arguments) reportValue(argument, looksShown)
      } else if (ts.isNewExpression(node) && /Error$/.test(node.expression.getText(tree))) {
        for (const argument of node.arguments ?? []) reportValue(argument, looksShown)
      } else if (ts.isPropertyAssignment(node) || ts.isVariableDeclaration(node)) {
        const name = node.name.getText(tree).replace(/['"]/g, '')
        if (SHOWN_NAMES.test(name)) reportValue(node.initializer, looksShown)
      } else if (
        ts.isBinaryExpression(node) &&
        node.operatorToken.kind === ts.SyntaxKind.EqualsToken &&
        SHOWN_NAMES.test(node.left.getText(tree))
      ) {
        reportValue(node.right, looksShown)
      }
      const text = textOf(node)
      if (text !== undefined && looksLikeSentence(text)) report(at(node), text)
      ts.forEachChild(node, visit)
    }

    if (shown) {
      const statement = tree.statements[0]
      if (statement && ts.isExpressionStatement(statement)) reportValue(statement.expression, shown)
    }
    visit(tree)
  }

  // The nodes of the markup have many shapes, and only a few matter here.
  type Node = any

  const scanExpression = (node: Node, shown?: (text: string) => boolean) =>
    // The bracket makes an object literal an expression.
    scanCode(`(${source.slice(node.start, node.end)})`, node.start - 1, shown)

  function scanAttribute(node: Node) {
    if (node.value === true) return
    const parts: Node[] = Array.isArray(node.value) ? node.value : [node.value]
    const shown = SHOWN_ATTRIBUTES.test(node.name)
    const text = parts.map((p) => (p.type === 'Text' ? p.data : GAP)).join('')
    if (shown && hasWord(text)) report(node.start, text)
    for (const p of parts) if (p.type === 'ExpressionTag') scanExpression(p.expression, shown ? hasWord : undefined)
  }

  function scanMarkup(node: Node): void {
    if (!node || typeof node !== 'object') return
    if (Array.isArray(node)) return node.forEach(scanMarkup)
    if (typeof node.type !== 'string') return
    if (node.type === 'Text') {
      if (hasWord(node.data)) report(node.start + node.raw.search(/\S/), node.data)
      return
    }
    if (node.type === 'Attribute') return scanAttribute(node)
    if (node.type === 'StyleDirective') return
    if (node.type === 'ExpressionTag') return scanExpression(node.expression, hasWord)
    if (node.name === 'style' || node.name === 'script' || node.name === 'code') return
    for (const [key, child] of Object.entries<Node>(node)) {
      if (!child || typeof child !== 'object') continue
      // `{#if …}`, `onclick={…}` and the like: code, but not shown itself.
      if (typeof child.start === 'number' && /Expression$|Literal$/.test(child.type ?? '')) scanExpression(child)
      else if (key !== 'metadata' && key !== 'parent' && key !== 'context' && key !== 'parameters') scanMarkup(child)
    }
  }

  if (file.endsWith('.svelte')) {
    const root: Node = parse(source, { modern: true })
    for (const script of [root.module, root.instance])
      if (script) scanCode(source.slice(script.content.start, script.content.end), script.content.start)
    scanMarkup(root.fragment)
  } else {
    scanCode(source, 0)
  }
  return [...found.entries()].sort(([a], [b]) => a - b).map(([, text]) => text)
}
