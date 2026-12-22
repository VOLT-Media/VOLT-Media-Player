export type TitleCredit = {
  person: { id: string; name: string; photoUrl: string | null };
  kind: "CAST" | "CREW"; character: string | null; job: string | null; position: number;
};
export type Person = {
  id: string; name: string; biography: string | null; photoUrl: string | null;
  birthday: string | null; deathday: string | null; birthplace: string | null;
  titles: { itemKind: "MOVIE" | "SERIES"; itemId: string; title: string; year: number | null; posterUrl: string | null;
    character: string | null; job: string | null; librarySlug: string; titleSlug: string }[];
};
