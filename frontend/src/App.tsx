import { useEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { Download, Flame, Hand, RefreshCcw, Sparkles, Zap } from "lucide-react";
import { createSnatch, fetchCollection, fetchMemes, logFailure, syncVotes } from "./api";
import { CornerRibbon } from "./components/CornerRibbon";
import { ImpactFX, useImpactFX } from "./components/ImpactFX";
import { LoadFailed } from "./components/LoadFailed";
import { NavBar } from "./components/NavBar";
import { PageHaze } from "./components/PageHaze";
import { ScatteredDecorations } from "./components/ScatteredDecorations";
import { ScratchCard } from "./components/ScratchCard";
import { CollectionPage } from "./pages/CollectionPage";
import { RankingPage } from "./pages/RankingPage";
import type { Meme, Page, RevealResponse, SnatchResponse } from "./types";

type Phase = "snatch" | "scratch" | "revealed";

const AREA_NAMES = ["Xの樹海", "インスタ山脈", "TikTok舞台", "Facebook古戦場"];
const PAGE_ORDER: Page[] = ["snatch", "collection", "ranking"];
const GUIDE: Record<Phase, string> = {
  snatch: "流れるカードから、狙った1枚をつかめ！",
  scratch: "銀をこすって、ミームの正体を暴け！",
  revealed: "これが、つかんだミームの正体だ！",
};
// 動きを減らす設定では、カードの入れ替わりもゆっくりにする
const FEED_INTERVAL = window.matchMedia("(prefers-reduced-motion: reduce)").matches ? 3200 : 820;

const pageFromHash = () => PAGE_ORDER.find((name) => location.hash === `#${name}`);

/** 画面が入れ替わったあと、キーボードと読み上げの位置を新しい中身へ移す */
const focusOnMount = (element: HTMLElement | null) => element?.focus();

export function App() {
  const [memes, setMemes] = useState<Meme[]>([]);
  const [cursor, setCursor] = useState(0);
  const [phase, setPhase] = useState<Phase>("snatch");
  const [page, setPage] = useState<Page>(() => pageFromHash() ?? "snatch");
  const [unseenCount, setUnseenCount] = useState(0);
  const [collectionCount, setCollectionCount] = useState(0);
  const [snatch, setSnatch] = useState<SnatchResponse | null>(null);
  const [reveal, setReveal] = useState<RevealResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [failed, setFailed] = useState(false);
  const [burst, setBurst] = useState(false);
  const [missed, setMissed] = useState(false);
  const [syncingVotes, setSyncingVotes] = useState(false);
  const [syncMessage, setSyncMessage] = useState("");
  const [cannonActive, fireCannon] = useImpactFX("cannon");
  const [resetRubble, triggerResetRubble] = useImpactFX("rubble");
  const [syncRubble, triggerSyncRubble] = useImpactFX("rubble");
  const snatchButton = useRef<HTMLButtonElement | null>(null);

  const loadCollectionCount = () => {
    fetchCollection()
      .then((data) => setCollectionCount(data.length))
      .catch(logFailure);
  };

  const load = () => {
    setLoading(true);
    setFailed(false);
    fetchMemes(true)
      .then(async (unseen) => {
        setUnseenCount(unseen.length);
        // 全ミームを既に見ている場合は全件にフォールバックしてゲームを継続可能にする
        const stream = unseen.length > 0 ? unseen : await fetchMemes(false);
        if (stream.length === 0) throw new Error("no memes");
        setMemes(stream);
      })
      .catch((err) => {
        logFailure(err);
        setFailed(true);
      })
      .finally(() => setLoading(false));
    loadCollectionCount();
  };

  useEffect(load, []);

  useEffect(() => {
    const followHash = () => {
      // 「本文へ」の #main のように、画面の名前でないものでは移らない
      const next = location.hash ? pageFromHash() : "snatch";
      if (next) setPage(next);
    };
    window.addEventListener("hashchange", followHash);
    return () => window.removeEventListener("hashchange", followHash);
  }, []);

  useEffect(() => {
    // つかんだ瞬間（burst）は流れを止め、つかんだカードを画面に残す
    if (page !== "snatch" || phase !== "snatch" || burst || memes.length === 0) return;
    const timer = window.setInterval(() => {
      setCursor((current) => (current + 1) % memes.length);
    }, FEED_INTERVAL);
    return () => window.clearInterval(timer);
  }, [page, phase, burst, memes.length]);

  const activeMeme = memes[cursor];
  const feed = useMemo(() => {
    if (!memes.length) return [];
    // 上へ抜けるカード・捕獲ラインのカード・次のカード
    return [-1, 0, 1].map((step) => {
      const position = (cursor + step + memes.length) % memes.length;
      return { step, meme: memes[position], area: AREA_NAMES[position % AREA_NAMES.length] };
    });
  }, [cursor, memes]);

  const navigate = (next: Page) => {
    location.hash = next;
    window.scrollTo(0, 0);
  };

  const handleSnatch = async () => {
    if (!activeMeme || burst) return;
    fireCannon();
    setBurst(true);
    setMissed(false);
    const score = 0.62 + Math.random() * 0.38;
    try {
      const response = await createSnatch(activeMeme, score);
      setSnatch(response);
      window.setTimeout(() => {
        setBurst(false);
        setPhase("scratch");
      }, 540);
    } catch (err) {
      logFailure(err);
      setBurst(false);
      setMissed(true);
    }
  };

  const resetRun = () => {
    triggerResetRubble();
    // 岩が崩れるのを見せてから、次の流れへ移る
    window.setTimeout(() => {
      flushSync(() => {
        setPhase("snatch");
        setSnatch(null);
        setReveal(null);
        setCursor((value) => (value + 5) % Math.max(memes.length, 1));
      });
      snatchButton.current?.focus();
    }, 260);
  };

  const handleSyncVotes = async () => {
    triggerSyncRubble();
    setSyncingVotes(true);
    setSyncMessage("");
    try {
      const { inserted_rows, total_rows } = await syncVotes();
      const total = `（全部で ${total_rows.toLocaleString("ja-JP")} 票）`;
      setSyncMessage(
        inserted_rows > 0
          ? `新しい票を ${inserted_rows.toLocaleString("ja-JP")} 件取り込みました${total}。`
          : `新しい票はありませんでした${total}。`,
      );
      if (inserted_rows > 0) loadCollectionCount();
    } catch (err) {
      logFailure(err);
      setSyncMessage("票を取り込めませんでした。少し待ってから、もう一度押してください。");
    } finally {
      setSyncingVotes(false);
    }
  };

  return (
    <>
      <a className="skip" href="#main">本文へ</a>
      <NavBar
        current={page}
        onNavigate={navigate}
        unseenCount={unseenCount}
        collectionCount={collectionCount}
      />
      <PageHaze value={PAGE_ORDER.indexOf(page)} />
      <ScatteredDecorations />
      <main id="main" className={burst ? "app-shell is-shaking" : "app-shell"}>
        <div className="topbar">
          <p className="eyebrow">超絶 電脳ミーム要塞</p>
          <h1>ネットの激流から<wbr />伝説をブッこ抜け！</h1>
        </div>

        {page === "collection" && <CollectionPage />}
        {page === "ranking" && <RankingPage />}
        {page === "snatch" && loading && (
          <p className="panel state-panel" role="status">ミーム弾薬を装填中…</p>
        )}
        {page === "snatch" && failed && <LoadFailed onRetry={load} />}
        {page === "snatch" && !loading && !failed && (
          <div className="game-grid">
            <section className="panel arena impact-lines">
              <CornerRibbon label={phase === "snatch" ? "SNATCH!!" : "OPEN!!"} />
              <div className="arena-head">
                <h2 className="section-title">爆速スクロール・スナッチ</h2>
                <p>{GUIDE[phase]}</p>
              </div>

              {phase === "snatch" && (
                <>
                  <div className="monitor">
                    <div className="target-line">
                      <Zap size={18} /> 捕獲ライン
                      <span>{memes.length}枚が放流中</span>
                    </div>
                    <div className="feed-lane">
                      {feed.map(({ step, meme, area }) => (
                        <article
                          key={`${meme.id}-${step}`}
                          className={["feed-card gone", "feed-card active", "feed-card"][step + 1]}
                          aria-hidden={step < 0}
                        >
                          <div className="feed-source">{area}</div>
                          <h3>{meme.name}</h3>
                          <p>{meme.description}</p>
                          <div className="feed-tags">
                            {meme.nsfw && <span className="danger">禁断</span>}
                            {(meme.tags || []).slice(0, 3).map((tag) => <span key={tag}>{tag}</span>)}
                          </div>
                        </article>
                      ))}
                    </div>
                    {missed && (
                      <p className="fail-note" role="alert">
                        逃げられた！ 通信を確かめて、もう一度つかんでください。
                      </p>
                    )}
                  </div>
                  <button ref={snatchButton} className="primary-button fx-button" onClick={handleSnatch}>
                    <Hand size={26} />
                    {burst ? "捕獲中…" : "今だ！スナッチ"}
                    <ImpactFX kind="cannon" active={cannonActive} />
                  </button>
                </>
              )}

              {phase === "scratch" && snatch && (
                <ScratchCard
                  snatch={snatch}
                  onReveal={(result) => {
                    setReveal(result);
                    setPhase("revealed");
                  }}
                />
              )}

              {phase === "revealed" && reveal && (
                <section className="revealed-card">
                  <p className="impact-copy">{reveal.message}</p>
                  <h3 ref={focusOnMount} tabIndex={-1}>{reveal.meme.name}</h3>
                  <p>{reveal.meme.context || reveal.meme.origin || reveal.meme.description}</p>
                  <div className="detail-grid">
                    <span><strong>出現年</strong>{reveal.meme.year || "不明"}</span>
                    <span><strong>広まった場所</strong>{reveal.meme.platform.join(" / ") || "不明"}</span>
                    <span><strong>剥離率</strong>{Math.round(reveal.revealed_ratio * 100)}%</span>
                    <span><strong>開封番号</strong>{reveal.reveal_id.slice(0, 8)}</span>
                  </div>
                  <button className="primary-button fx-button" onClick={resetRun}>
                    <RefreshCcw size={22} />
                    次の激流へ
                    <ImpactFX kind="rubble" active={resetRubble} />
                  </button>
                </section>
              )}
            </section>

            <aside className="side-stack">
              <section className="panel">
                <h2 className="section-title">禁断の戦況</h2>
                <div className="status-grid">
                  <div><Sparkles size={18} /><strong>{snatch ? "捕獲済" : "探索中"}</strong><span>カード</span></div>
                  <div><Flame size={18} /><strong>{reveal ? "開封済" : "未開封"}</strong><span>銀はがし</span></div>
                </div>
              </section>
              <section className="panel note-card">
                <h2 className="section-title">遊び方</h2>
                <ol>
                  <li><span className="phrase">黄色いカードが、つかめる1枚。</span><span className="phrase">「今だ！スナッチ」で捕獲。</span></li>
                  <li>銀を66%はがすと開封。</li>
                  <li>正体を見たら「次の激流へ」。</li>
                </ol>
                <p>
                  つかんだカードは、コレクションには並びません。<span className="phrase">コレクションとランキングは、みんなの投票で決まります。</span>
                </p>
              </section>
              <section className="panel note-card">
                <h2 className="section-title">みんなの投票</h2>
                <p>票は<a href="https://torifo.github.io/meme-fortress-www/">ミームを選り分ける画面</a>で集めています。<span className="phrase">新しい票が届いていれば、</span><span className="phrase">コレクションと</span><span className="phrase">ランキングに加えます。</span></p>
                <button className="secondary-button sync-button fx-button" onClick={handleSyncVotes} disabled={syncingVotes}>
                  <Download size={18} />
                  <ImpactFX kind="rubble" active={syncRubble} />
                  {syncingVotes ? "取り込み中…" : "新しい票を取り込む"}
                </button>
                <p role="status">{syncMessage}</p>
              </section>
            </aside>
          </div>
        )}
      </main>
    </>
  );
}
