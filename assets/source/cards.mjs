// Turns cards.html into the pictures of the front page. Needs a Mac with
// Google Chrome, and img2webp and cwebp (brew install webp):
//
//   npm install --no-save playwright-core && node assets/source/cards.mjs
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright-core'

const here = dirname(fileURLToPath(import.meta.url))
const out = join(here, '..', 'front-page')
const work = mkdtempSync(join(tmpdir(), 'flick-cards-'))
const browser = await chromium.launch({ channel: 'chrome', headless: true })

async function page(width, height, scale) {
  const p = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: scale })
  await p.goto('file://' + join(here, 'cards.html'))
  return p
}
const take = async (p, file, ...args) => {
  await p.evaluate(a => draw(...a), args)
  await p.screenshot({ path: file, omitBackground: true })
}

const still = await page(820, 680, 2)
for (const theme of ['light', 'dark']) {
  for (const scene of ['change', 'anywhere', 'asks']) {
    const png = join(work, 'still.png')
    await take(still, png, scene, theme)
    execFileSync('cwebp', ['-quiet', '-q', '90', '-alpha_q', '100', png, '-o', join(out, `card-${scene}-${theme}.webp`)])
  }
}

// The first one moves: 8 seconds, 15 pictures a second, over and over.
const loop = await page(820, 680, 1.5)
const FPS = 15, SECONDS = 8
for (const theme of ['light', 'dark']) {
  const frames = []
  for (let i = 0; i < FPS * SECONDS; i++) {
    const png = join(work, `${theme}-${String(i).padStart(3, '0')}.png`)
    await take(loop, png, 'say', theme, i / FPS)
    frames.push(png)
  }
  execFileSync('img2webp', ['-loop', '0', '-lossy', '-q', '88', '-m', '4', '-d', String(Math.round(1000 / FPS)), ...frames, '-o', join(out, `card-say-${theme}.webp`)], { stdio: 'ignore' })
}

const social = await page(1280, 640, 1)
await take(social, join(here, '..', 'social-preview.png'), 'social', '')
await browser.close()
rmSync(work, { recursive: true })
