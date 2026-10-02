"use client";
import React, { useRef, useState } from "react";
import {
  motion,
  useMotionValue,
  useSpring,
  useMotionTemplate,
} from "motion/react";
import { cn } from "@/lib/utils";

export const CometCard = ({
  className,
  children,
}: {
  className?: string;
  children: React.ReactNode;
}) => {
  const ref = useRef<HTMLDivElement>(null);
  const [hovered, setHovered] = useState(false);

  const x = useMotionValue(50);
  const y = useMotionValue(50);

  const glareX = useSpring(x, { stiffness: 800, damping: 40, mass: 0.4 });
  const glareY = useSpring(y, { stiffness: 800, damping: 40, mass: 0.4 });

  const glareBackground = useMotionTemplate`radial-gradient(circle at ${glareX}% ${glareY}%, rgba(255, 255, 255, 0.9) 10%, rgba(255, 255, 255, 0.75) 20%, rgba(255, 255, 255, 0) 80%)`;

  const handleMouseMove = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!ref.current) return;

    const rect = ref.current.getBoundingClientRect();

    x.set(Math.max(0, Math.min(100, (e.clientX - rect.left) / rect.width * 100)));
    y.set(Math.max(0, Math.min(100, (e.clientY - rect.top) / rect.height * 100)));
  };

  return (
    <div
      ref={ref}
      className={cn("comet-card relative rounded-2xl", className)}
      onMouseEnter={event => { setHovered(true); handleMouseMove(event); }}
      onMouseMove={handleMouseMove}
      onMouseLeave={() => setHovered(false)}
    >
      {children}
      <motion.div
        className="comet-card-glare pointer-events-none absolute inset-0 z-50 h-full w-full rounded-[16px] mix-blend-overlay"
        aria-hidden="true"
        style={{ background: glareBackground }}
        initial={{ opacity: 0 }}
        animate={{ opacity: hovered ? 0.3 : 0 }}
        transition={{ duration: 0.2 }}
      />
    </div>
  );
};
