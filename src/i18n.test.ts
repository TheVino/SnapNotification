import { expect, it } from 'vitest'
import { TABLES, t } from './i18n'

it('both tables have the same keys and no empty value', () => {
  expect(Object.keys(TABLES.en).sort()).toEqual(Object.keys(TABLES.pt).sort())
  for (const table of Object.values(TABLES)) for (const v of Object.values(table)) expect(v.trim()).not.toBe('')
})

it('answers in the asked language', () => {
  expect(t('pt', 'language')).toBe('Idioma')
  expect(t('en', 'language')).toBe('Language')
})
