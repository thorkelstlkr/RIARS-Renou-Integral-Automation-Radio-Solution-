import { useLayoutEffect, useRef } from "react";
import "./style.css";
import "./thumb.css";
import { dress, type Style } from "./style";

/** A style, drawn small: the page with its logo, two lines of text and the button. */
export default function Thumb({ style, letters, small }: { style: Style; letters?: "title" | "text"; small?: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (box.current) dress(box.current, style);
  }, [style]);
  return (
    <div ref={box} className={`look-thumb${small ? " small" : ""}`} aria-hidden="true">
      {letters ? <b className={letters}>Aa</b> : (
        <div className="sheet">
          <span className="cover"><i className="logo" /></span>
          <span className="lines"><b className="title">Aa</b><i className="line" /><i className="button" /></span>
        </div>
      )}
    </div>
  );
}
