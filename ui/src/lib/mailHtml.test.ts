import { describe, expect, it } from 'vitest'
import tauriConf from '../../../src-tauri/tauri.conf.json?raw'
import { escapeAttribute, escapeTextToHtml, quotableBody } from './mailHtml'

describe('quotableBody', () => {
  const attack = 'hi <img src=x onerror="alert(1)">'

  it.each([null, undefined, ''])('escapes text that looks like HTML (html: %j)', (html) => {
    expect(quotableBody(attack, html)).toBe('hi &lt;img src=x onerror="alert(1)"&gt;')
  })

  it('handles a mail without any body', () => {
    expect(quotableBody(null, null)).toBe('')
  })
})

describe('escapeTextToHtml', () => {
  it('keeps line breaks and existing entities visible', () => {
    expect(escapeTextToHtml('a &lt; b\r\nc\nd')).toBe('a &amp;lt; b<br>c<br>d')
  })
})

describe('escapeAttribute', () => {
  it('keeps the value inside its quotes', () => {
    expect(escapeAttribute(`"><b> 'x' &`)).toBe('&quot;&gt;&lt;b&gt; &#39;x&#39; &amp;')
  })
})

describe('content security policy', () => {
  const { security } = JSON.parse(tauriConf).app

  it('only runs the scripts of the app', () => {
    expect(security.csp['script-src']).toBe("'self'")
    expect(security.csp['object-src']).toBe("'none'")
    expect(security.dangerousDisableAssetCspModification).toEqual(['style-src'])
  })
})
