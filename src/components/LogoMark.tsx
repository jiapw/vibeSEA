export default function LogoMark({ size = 64 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 96 96" aria-hidden="true">
      <defs>
        <linearGradient id="lm-bg" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stopColor="#343a6e" />
          <stop offset="1" stopColor="#131427" />
        </linearGradient>
        <linearGradient id="lm-m1" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#9aa6ff" />
          <stop offset="1" stopColor="#5866e0" />
        </linearGradient>
        <linearGradient id="lm-m2" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#6d7cf0" />
          <stop offset="1" stopColor="#3d49b8" />
        </linearGradient>
        <radialGradient id="lm-sun" cx="0.5" cy="0.4" r="0.6">
          <stop offset="0" stopColor="#ffe9b0" />
          <stop offset="1" stopColor="#ffb46b" />
        </radialGradient>
        <clipPath id="lm-clip">
          <rect x="6" y="6" width="84" height="84" rx="18" />
        </clipPath>
      </defs>
      <g clipPath="url(#lm-clip)">
        <rect x="6" y="6" width="84" height="84" fill="url(#lm-bg)" />
        <circle cx="62" cy="33" r="11" fill="url(#lm-sun)" />
        <path d="M2 90 L34 45 L52 67 L63 54 L94 90 Z" fill="url(#lm-m2)" opacity="0.85" />
        <path d="M-4 94 L28 52 L48 75 L59 62 L100 94 Z" fill="url(#lm-m1)" />
      </g>
      <rect
        x="6"
        y="6"
        width="84"
        height="84"
        rx="18"
        fill="none"
        stroke="#ffffff"
        strokeOpacity="0.08"
      />
    </svg>
  )
}
