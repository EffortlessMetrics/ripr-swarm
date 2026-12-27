type Persist = (version: number) => { version: number; migrated: boolean };

const persistImpl = (version: number) => {
  const current = 1;
  return { version, migrated: version < current };
};

export const persist = persistImpl as unknown as Persist;
