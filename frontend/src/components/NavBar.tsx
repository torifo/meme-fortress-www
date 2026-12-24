import { Archive, BarChart2, Zap } from "lucide-react";
import type { Page } from "../types";

export function NavBar({
  current,
  onNavigate,
  unseenCount,
  collectionCount,
}: {
  current: Page;
  onNavigate: (page: Page) => void;
  unseenCount: number;
  collectionCount: number;
}) {
  return (
    <header className="navbar">
      <nav aria-label="画面の切り替え">
        <button
          className="nav-btn"
          aria-current={current === "snatch" ? "page" : undefined}
          onClick={() => onNavigate("snatch")}
        >
          <Zap size={18} />
          スナッチ
          {unseenCount > 0 && <span className="badge">{unseenCount}</span>}
        </button>
        <button
          className="nav-btn"
          aria-current={current === "collection" ? "page" : undefined}
          onClick={() => onNavigate("collection")}
        >
          <Archive size={18} />
          コレクション
          {collectionCount > 0 && <span className="badge">{collectionCount}</span>}
        </button>
        <button
          className="nav-btn"
          aria-current={current === "ranking" ? "page" : undefined}
          onClick={() => onNavigate("ranking")}
        >
          <BarChart2 size={18} />
          ランキング
        </button>
      </nav>
    </header>
  );
}
