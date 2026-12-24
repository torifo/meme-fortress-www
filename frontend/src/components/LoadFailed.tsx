import { RefreshCcw } from "lucide-react";

export function LoadFailed({ onRetry }: { onRetry: () => void }) {
  return (
    <section className="panel state-panel" role="alert">
      <h2 className="section-title">激流がせき止められた！</h2>
      <p>
        <span className="phrase">ミームを読み込めませんでした。</span>
        <span className="phrase">通信を確かめて、もう一度読み込んでください。</span>
      </p>
      <button className="primary-button" onClick={onRetry}>
        <RefreshCcw size={22} />
        もう一度読み込む
      </button>
    </section>
  );
}
