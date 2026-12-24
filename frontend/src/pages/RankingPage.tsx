import { useEffect, useState } from "react";
import { BarChart2 } from "lucide-react";
import { fetchRanking, logFailure } from "../api";
import { LoadFailed } from "../components/LoadFailed";
import type { RankingMeme } from "../types";

type SortKey = "collect_count" | "collect_ratio" | "total_votes";

export function RankingPage() {
  const [items, setItems] = useState<RankingMeme[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [sortKey, setSortKey] = useState<SortKey>("collect_count");

  const load = () => {
    setFailed(false);
    fetchRanking()
      .then(setItems)
      .catch((err) => {
        logFailure(err);
        setFailed(true);
      });
  };
  useEffect(load, []);

  if (failed) return <LoadFailed onRetry={load} />;
  if (!items) return <p className="panel state-panel" role="status">ランキング集計中…</p>;

  const sorted = [...items].sort((a, b) => b[sortKey] - a[sortKey]);

  return (
    <div className="list-page">
      <section className="panel list-header">
        <h2 className="section-title">
          <BarChart2 size={20} /> 人気ミームランキング
        </h2>
        <p>
          <span className="phrase">「集めた」票の多い <strong>{items.length}</strong> 件。</span>
          <span className="phrase">集めた率は、全部の票のうち「集めた」票の割合です。</span>
        </p>
        <div className="sort-buttons" role="group" aria-label="並び替え">
          <span>並び替え：</span>
          {(
            [
              ["collect_count", "集めた数"],
              ["collect_ratio", "集めた率"],
              ["total_votes", "投票数"],
            ] as [SortKey, string][]
          ).map(([key, label]) => (
            <button
              key={key}
              className="sort-btn"
              aria-pressed={sortKey === key}
              onClick={() => setSortKey(key)}
            >
              {label}
            </button>
          ))}
        </div>
      </section>

      {items.length === 0 && (
        <p className="panel state-panel">
          まだ票がありません。「スナッチ」の画面で「新しい票を取り込む」を押すと、ここに並びます。
        </p>
      )}

      <ol className="ranking-list">
        {sorted.map((meme, index) => (
          <li key={meme.id} className="ranking-row">
            <span className={index < 3 ? `rank-num medal medal-${index + 1}` : "rank-num"}>{index + 1}</span>
            <div className="ranking-info">
              <h3>{meme.name}</h3>
              <span className="meme-era">{meme.era || "時代不明"}</span>
            </div>
            <div className="ranking-stats">
              <span className="stat collect">集めた {meme.collect_count}</span>
              <div className="ratio-bar">
                <i style={{ width: `${meme.collect_ratio * 100}%` }} />
              </div>
              <span className="stat ratio">
                {Math.round(meme.collect_ratio * 100)}%
              </span>
              <span className="stat total">{meme.total_votes}票</span>
            </div>
          </li>
        ))}
      </ol>
    </div>
  );
}
