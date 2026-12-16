import React from "react";

export const BrandLogo: React.FC<{ className?: string }> = ({ className = "h-7 w-7" }) => {
  return (
    <svg
      viewBox="0 0 32 32"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      className={className}
      aria-label="Trans Console TC-Next"
    >
      {/* 锐利工业风品牌底座：纯色 Cloudflare 橙 + 简洁几何桥接核心，无花哨渐变与光晕 */}
      <rect width="32" height="32" rx="6" fill="#F38020" />
      <path
        d="M8.5 11.5L13.5 16L8.5 20.5"
        stroke="#FFFFFF"
        strokeWidth="2.4"
        strokeLinecap="square"
        strokeLinejoin="miter"
      />
      <path
        d="M16 11.5H23.5M19.75 11.5V20.5"
        stroke="#FFFFFF"
        strokeWidth="2.4"
        strokeLinecap="square"
      />
      <rect x="21.5" y="18.2" width="2.4" height="2.4" fill="#FFFFFF" fillOpacity="0.85" />
    </svg>
  );
};
