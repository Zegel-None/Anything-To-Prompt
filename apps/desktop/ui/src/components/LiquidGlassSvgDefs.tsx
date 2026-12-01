import React, { useMemo } from "react";

/**
 * Procedural optical lens normal/displacement map for Apple iOS 26 / macOS Tahoe-style Liquid Glass (#6b).
 *
 * Uses pure SVG `feDisplacementMap` with a smooth convex-bezel normal map encoded as an inline SVG data URI
 * (original math, zero external dependencies, 100% commercial-safe).
 *
 * R channel = horizontal refractive deflection (128 = neutral, <128 / >128 deflects inward along edges)
 * G channel = vertical refractive deflection (128 = neutral, <128 / >128 deflects inward along top/bottom bezel)
 */
export const LiquidGlassSvgDefs: React.FC = () => {
  const displacementMapDataUri = useMemo(() => {
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
      <defs>
        <linearGradient id="rx" x1="0%" y1="0%" x2="100%" y2="0%">
          <stop offset="0%" stop-color="rgb(240,128,128)"/>
          <stop offset="12%" stop-color="rgb(154,128,128)"/>
          <stop offset="50%" stop-color="rgb(128,128,128)"/>
          <stop offset="88%" stop-color="rgb(102,128,128)"/>
          <stop offset="100%" stop-color="rgb(16,128,128)"/>
        </linearGradient>
        <linearGradient id="gy" x1="0%" y1="0%" x2="0%" y2="100%">
          <stop offset="0%" stop-color="rgb(128,242,128)"/>
          <stop offset="14%" stop-color="rgb(128,156,128)"/>
          <stop offset="50%" stop-color="rgb(128,128,128)"/>
          <stop offset="86%" stop-color="rgb(128,100,128)"/>
          <stop offset="100%" stop-color="rgb(128,14,128)"/>
        </linearGradient>
      </defs>
      <rect width="256" height="256" fill="rgb(128,128,128)"/>
      <rect width="256" height="256" rx="34" fill="url(#rx)" style="mix-blend-mode:hard-light"/>
      <rect width="256" height="256" rx="34" fill="url(#gy)" opacity="0.72"/>
    </svg>`;
    return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
  }, []);

  return (
    <svg
      aria-hidden="true"
      focusable="false"
      width="0"
      height="0"
      style={{
        position: "fixed",
        width: 0,
        height: 0,
        pointerEvents: "none",
        overflow: "hidden",
      }}
    >
      <defs>
        <filter
          id="atp-liquid-lens"
          x="-6%"
          y="-6%"
          width="112%"
          height="112%"
          colorInterpolationFilters="sRGB"
        >
          <feImage
            href={displacementMapDataUri}
            result="lensMap"
            preserveAspectRatio="none"
          />
          <feDisplacementMap
            in="SourceGraphic"
            in2="lensMap"
            scale="11"
            xChannelSelector="R"
            yChannelSelector="G"
            result="refracted"
          />
          <feGaussianBlur in="refracted" stdDeviation="0.35" result="smoothLens" />
        </filter>
      </defs>
    </svg>
  );
};
