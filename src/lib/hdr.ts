export const isHdr = (path: string): boolean => /\.(hdr|rgbe|exr)$/i.test(path)

// Nonnegative finite IEEE binary16 values, indexed by their raw bits.
// Build this once, then apply exposure and tone mapping once per possible
// channel value instead of evaluating powers for every pixel on every drag.
const linear = Float32Array.from({ length: 0x7c00 }, (_, bits) => {
  const exp = bits >> 10
  const fraction = bits & 1023
  return exp === 0 ? fraction * 2 ** -24 : (1 + fraction / 1024) * 2 ** (exp - 15)
})

export function hdrRenderer(canvas: HTMLCanvasElement, buffer: ArrayBuffer) {
  // Layout shared with hdr::preview. Source dimensions drive zoom and the
  // status bar even for a downsampled preview.
  const [width, height, w, h] = new Uint32Array(buffer, 0, 4)
  const pixels = new Uint16Array(buffer, 16)
  if (!w || !h || w * h * 4 !== pixels.length) throw new Error('Invalid HDR preview')
  canvas.width = w
  canvas.height = h
  const ctx = canvas.getContext('2d')
  if (!ctx) throw new Error('Canvas unavailable')
  const image = ctx.createImageData(w, h)
  const dst = image.data
  const lut = new Uint8ClampedArray(linear.length)
  for (let i = 3; i < pixels.length; i += 4) dst[i] = pixels[i] / 257

  const draw = (ev: number) => {
    const gain = 2 ** ev
    for (let i = 0; i < linear.length; i++) {
      const value = linear[i] * gain
      const v = value / (1 + value)
      lut[i] = 255 * (v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055)
    }
    for (let i = 0; i < pixels.length; i += 4) {
      dst[i] = lut[pixels[i]]
      dst[i + 1] = lut[pixels[i + 1]]
      dst[i + 2] = lut[pixels[i + 2]]
    }
    ctx.putImageData(image, 0, 0)
  }
  return { width, height, draw }
}
