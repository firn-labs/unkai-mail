import { beforeEach, expect, it, vi } from 'vitest'

let stored: Record<string, unknown> = {}
vi.mock('./api', () => ({
  settings: {
    getAppSettings: vi.fn(async () => ({ ...stored })),
    updateAppSettings: vi.fn(async ({ newSettings }) => {
      stored = { ...newSettings }
    }),
  },
}))
import * as api from './api'
import { changeAppSettings, changedFields } from './appSettings'

beforeEach(() => {
  stored = { ui_scale: 1, mcp_port: 1 }
})

it('keeps both of two changes made at the same time', async () => {
  await Promise.all([
    changeAppSettings((s) => (s.ui_scale = 2)),
    changeAppSettings((s) => (s.mcp_port = 5)),
  ])
  expect(stored).toEqual({ ui_scale: 2, mcp_port: 5 })
})

it('goes on after a failed save', async () => {
  vi.mocked(api.settings.updateAppSettings).mockRejectedValueOnce(new Error('disk full'))
  await expect(changeAppSettings((s) => (s.ui_scale = 2))).rejects.toThrow('disk full')
  await changeAppSettings((s) => (s.mcp_port = 5))
  expect(stored).toEqual({ ui_scale: 1, mcp_port: 5 })
})

it('finds the changed fields', () => {
  expect(changedFields({ a: 1, b: [1], c: 'x' }, { a: 1, b: [1, 2], c: 'x' })).toEqual({ b: [1, 2] })
})
