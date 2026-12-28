import { expect, it } from 'vitest'
import { newer } from './update'

it('compares versions as numbers', () => {
  expect(newer('v1.10.0', '1.9.2')).toBe(true)
  expect(newer('v2.0.0', '1.9.9')).toBe(true)
  expect(newer('v1.1.1', '1.1.0')).toBe(true)
  expect(newer('v1.1.0', '1.1.0')).toBe(false)
  expect(newer('v1.0.9', '1.1.0')).toBe(false) // a build newer than the last release
  expect(newer('nightly', '1.1.0')).toBe(false)
})
