import { useEffect, useRef, useState } from "react";
import { createReveal, logFailure } from "../api";
import type { RevealResponse, SnatchResponse } from "../types";

// ここまではがすと開封。その55%を越えると、こすっている間メーターが震える
const GOAL = 0.66;
const NEAR = GOAL * 0.55;

export function ScratchCard({
  snatch,
  onReveal,
}: {
  snatch: SnatchResponse;
  onReveal: (result: RevealResponse) => void;
}) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [ratio, setRatio] = useState(0);
  const [rubbing, setRubbing] = useState(false);
  const [opening, setOpening] = useState<"no" | "busy" | "failed">("no");
  const doneRef = useRef(false);
  const lastPos = useRef<{ x: number; y: number } | null>(null);
  const keyStrokes = useRef(0);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const rect = canvas.getBoundingClientRect();
    const scale = window.devicePixelRatio || 1;
    canvas.width = Math.floor(rect.width * scale);
    canvas.height = Math.floor(rect.height * scale);
    // 削るたびに画素を数えるので、読み出しの速い置き方にする
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) return;
    ctx.scale(scale, scale);
    ctx.fillStyle = "#b8bcc5";
    ctx.fillRect(0, 0, rect.width, rect.height);
    ctx.fillStyle = "#2b2f38";
    ctx.font = "900 24px 'Noto Sans JP', sans-serif";
    ctx.textAlign = "center";
    ctx.fillText("禁断の銀はがし", rect.width / 2, rect.height / 2 - 8);
    ctx.font = "700 16px 'Noto Sans JP', sans-serif";
    ctx.fillText("こすれ！カリカリカリ！", rect.width / 2, rect.height / 2 + 24);
    canvas.focus();
  }, [snatch.snatch_id]);

  // コインの接地エッジを模した楕円ブラシ。
  // 長軸を ╲（左上→右下, 45deg）に固定する。
  // → ╱方向（右上→左下）に動かすと長辺を横に掃くため削れる面積が最大、
  //   ╲方向（左上→右下）に動かすと薄い辺をなぞるため面積が最小になる。
  const COIN_LONG = 38;
  const COIN_SHORT = 8;
  const COIN_ANGLE = Math.PI / 4;

  const stampCoin = (ctx: CanvasRenderingContext2D, x: number, y: number) => {
    ctx.beginPath();
    ctx.ellipse(x, y, COIN_LONG, COIN_SHORT, COIN_ANGLE, 0, Math.PI * 2);
    ctx.fill();
  };

  const open = async (revealedRatio: number) => {
    setOpening("busy");
    try {
      onReveal(await createReveal(snatch.snatch_id, revealedRatio));
    } catch (err) {
      logFailure(err);
      setOpening("failed");
    }
  };

  const scratch = (clientX: number, clientY: number) => {
    const canvas = canvasRef.current;
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx || doneRef.current) return;

    const rect = canvas.getBoundingClientRect();
    const x = clientX - rect.left;
    const y = clientY - rect.top;
    // 画面の向きや幅が途中で変わっても、指の位置と削れる位置をそろえる
    ctx.setTransform(canvas.width / rect.width, 0, 0, canvas.height / rect.height, 0, 0);
    ctx.globalCompositeOperation = "destination-out";

    // 前回位置との間を補間して連続したストロークにする（楕円が薄いため隙間防止）
    const last = lastPos.current;
    if (last) {
      const dist = Math.hypot(x - last.x, y - last.y);
      const steps = Math.max(1, Math.ceil(dist / 3));
      for (let s = 1; s <= steps; s++) {
        const t = s / steps;
        stampCoin(ctx, last.x + (x - last.x) * t, last.y + (y - last.y) * t);
      }
    } else {
      stampCoin(ctx, x, y);
    }
    lastPos.current = { x, y };

    const image = ctx.getImageData(0, 0, canvas.width, canvas.height);
    let cleared = 0;
    for (let i = 3; i < image.data.length; i += 16) {
      if (image.data[i] === 0) cleared += 1;
    }
    const nextRatio = Math.min(cleared / (image.data.length / 16), 1);
    setRatio(nextRatio);

    if (nextRatio > GOAL) {
      doneRef.current = true;
      open(nextRatio);
    }
  };

  // こすれない人のために、Enter・スペースを押すたびに横へひと筋ずつ、上から削る
  const scratchByKey = (event: React.KeyboardEvent<HTMLCanvasElement>) => {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    const rect = event.currentTarget.getBoundingClientRect();
    const y = (26 + 52 * keyStrokes.current++) % rect.height;
    lastPos.current = { x: 0, y };
    scratch(rect.right, rect.top + y);
    lastPos.current = null;
  };

  const release = () => {
    lastPos.current = null;
    setRubbing(false);
  };

  const percent = Math.round(ratio * 100);

  return (
    <section className="scratch-stage">
      <div className={rubbing && ratio > NEAR ? "scratch-meter is-near" : "scratch-meter"}>
        <span>剥離率 <strong>{percent}%</strong></span>
        <div
          className="scratch-bar"
          role="progressbar"
          aria-label="剥離率"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent}
        >
          <i style={{ width: `${percent}%` }} />
          <b style={{ left: `${GOAL * 100}%` }} />
        </div>
        <span>{GOAL * 100}%で開封</span>
      </div>
      <div className="postcard">
        <div className="postcard-top">
          <span>{snatch.postcard_code}</span>
          <strong>未開封・銀はがしポストカード</strong>
        </div>
        <div className="scratch-area">
          <div className="secret-content">
            <p className="secret-kicker">衝撃の核心</p>
            <h3>{snatch.meme.name}</h3>
            <p>{snatch.meme.description}</p>
            <div className="secret-meta">
              <span>{snatch.meme.era || "時代不明"}</span>
              <span>{snatch.meme.year || "????"}</span>
              {snatch.meme.nsfw && <span className="danger">禁断</span>}
            </div>
          </div>
          <canvas
            ref={canvasRef}
            className="scratch-canvas"
            role="button"
            tabIndex={0}
            aria-label="銀はがし。Enter キーを押すたびに削れます"
            onKeyDown={scratchByKey}
            onPointerDown={(event) => {
              lastPos.current = null;
              setRubbing(true);
              scratch(event.clientX, event.clientY);
            }}
            onPointerMove={(event) => {
              if (event.buttons === 1) scratch(event.clientX, event.clientY);
            }}
            onPointerUp={release}
            onPointerLeave={release}
          />
        </div>
      </div>
      {opening === "busy" && <p className="impact-copy">ズババババ！開封の証を刻印中！</p>}
      {opening === "failed" && (
        <>
          <p className="fail-note" role="alert">
            開封を記録できませんでした。通信を確かめて、もう一度開封してください。
          </p>
          <button className="primary-button" onClick={() => open(ratio)}>もう一度開封する</button>
        </>
      )}
    </section>
  );
}
