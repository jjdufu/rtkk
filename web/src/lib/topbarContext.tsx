import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";

export interface TopBarSlot {
  left?: ReactNode;
  right?: ReactNode;
}

interface TopBarContextValue {
  slot: TopBarSlot | null;
  setSlot: (next: TopBarSlot | null) => void;
}

const TopBarContext = createContext<TopBarContextValue | null>(null);

export function TopBarProvider({ children }: { children: ReactNode }) {
  const [slot, setSlot] = useState<TopBarSlot | null>(null);
  const value = useMemo<TopBarContextValue>(() => ({ slot, setSlot }), [slot]);
  return <TopBarContext.Provider value={value}>{children}</TopBarContext.Provider>;
}

export function useTopBarSlotValue(): TopBarSlot | null {
  return useContext(TopBarContext)?.slot ?? null;
}

export function useTopBarSlot(slot: TopBarSlot | null): void {
  const ctx = useContext(TopBarContext);
  const setSlot = ctx?.setSlot;
  useEffect(() => {
    if (!setSlot) {
      return undefined;
    }
    setSlot(slot);
    return () => {
      setSlot(null);
    };
  }, [setSlot, slot]);
}
