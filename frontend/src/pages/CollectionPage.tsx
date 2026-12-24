import { useEffect, useState } from "react";
import { Archive, Star } from "lucide-react";
import { fetchCollection, logFailure } from "../api";
import { LoadFailed } from "../components/LoadFailed";
import type { CollectionMeme } from "../types";

// 並び順だけを決める。ここに無い時代は最後に並ぶ
const ERA_ORDER = [
  "フラッシュ倉庫時代",
  "ニコニコ動画時代前期",
  "ニコニコ動画時代後期",
  "Twitter時代以前",
  "時事ニュースネットミームバブル",
  "Twitter爆発時代",
  "Twitter時代ネットミーム戦国時代",
  "平成終期〜令和の幕開け",
  "TikTok時代",
  "静止画大喜利ミーム時代",
  "TikTok時代以降",
];
const eraRank = (era: string) => (ERA_ORDER.includes(era) ? ERA_ORDER.indexOf(era) : ERA_ORDER.length);

export function CollectionPage() {
  const [items, setItems] = useState<CollectionMeme[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [selectedEra, setSelectedEra] = useState<string>("all");

  const load = () => {
    setFailed(false);
    fetchCollection()
      .then(setItems)
      .catch((err) => {
        logFailure(err);
        setFailed(true);
      });
  };
  useEffect(load, []);

  if (failed) return <LoadFailed onRetry={load} />;
  if (!items) return <p className="panel state-panel" role="status">コレクション読込中…</p>;

  const eras = [...new Set(items.flatMap((item) => item.era ?? []))].sort((a, b) => eraRank(a) - eraRank(b));
  const filtered =
    selectedEra === "all" ? items : items.filter((item) => item.era === selectedEra);

  return (
    <div className="list-page">
      <section className="panel list-header">
        <h2 className="section-title">
          <Archive size={20} /> 電脳ミーム大百科
        </h2>
        <p>
          <span className="phrase">みんなの投票で集まった <strong>{items.length}</strong> 件。</span>
          <span className="phrase">「集めた」票の多い順です。</span>
        </p>
      </section>

      {items.length === 0 && (
        <p className="panel state-panel">
          まだ1件も集まっていません。「スナッチ」の画面で「新しい票を取り込む」を押すと、ここに並びます。
        </p>
      )}

      <div className="era-tabs" role="group" aria-label="時代で絞り込む">
        {["all", ...eras].map((era) => (
          <button
            key={era}
            className="era-tab"
            aria-pressed={selectedEra === era}
            onClick={() => setSelectedEra(era)}
          >
            {era === "all" ? "全時代" : era}
            <span className="era-count">
              {era === "all"
                ? items.length
                : items.filter((i) => i.era === era).length}
            </span>
          </button>
        ))}
      </div>

      <div className="collection-grid">
        {filtered.map((meme, rank) => (
          <article key={meme.id} className="collection-card">
            <div className="collection-rank">
              {rank < 3 ? <Star size={16} fill="var(--highlight)" /> : null}
              #{rank + 1}
            </div>
            <h3>{meme.name}</h3>
            {meme.name_en && <p className="name-en">{meme.name_en}</p>}
            <p className="meme-desc">{meme.description}</p>
            <div className="collection-meta">
              <span>{meme.era || "時代不明"}</span>
              {meme.year && <span>{meme.year}年</span>}
              <span className="collect-badge">集めた票 {meme.collect_count}</span>
              {meme.nsfw && <span className="danger">禁断</span>}
            </div>
            <div className="collection-tags">
              {meme.tags.slice(0, 4).map((tag) => (
                <span key={tag}>{tag}</span>
              ))}
            </div>
          </article>
        ))}
      </div>
    </div>
  );
}
