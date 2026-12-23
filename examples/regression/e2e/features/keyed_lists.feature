@check_keyed_lists
Feature: Check that keyed lists and ShowLet update in the browser

	Scenario: Hydrated rows keep their state when the list changes
		Given I load the path /keyed-lists
		When I wait 500ms
		Then I see names has the text a0;b0;c0;end
		And I see numbers has the text 0=1;1=2;2=3;end
		When I click the button row-a
		And I click the button row-c
		And I click the button row-c
		Then I see names has the text a1;b0;c2;end
		When I click the button reverse
		Then I see names has the text c2;b0;a1;end
		And I see numbers has the text 0=3;1=2;2=1;end
		When I click the button insert
		Then I see names has the text c2;d0;b0;a1;end
		And I see numbers has the text 0=3;1=4;2=2;3=1;end
		When I click the button remove
		Then I see names has the text c2;d0;a1;end
		And I see numbers has the text 0=3;1=4;2=1;end
		When I click the button row-a
		And I click the button reverse
		Then I see names has the text a2;d0;c2;end
		When I click the button clear
		Then I see names has the text end
		And I see numbers has the text end

	Scenario: Rows created in the browser behave like hydrated ones
		Given I see the app
		And I can access regression test keyed-lists
		When I wait 200ms
		And I click the button row-b
		And I click the button reverse
		And I click the button insert
		Then I see names has the text c0;d0;b1;a0;end
		And I see numbers has the text 0=3;1=4;2=2;3=1;end

	Scenario: ShowLet follows its value
		Given I load the path /keyed-lists
		When I wait 500ms
		Then I see selected has the text nothing
		When I click the button select-x
		Then I see selected has the text x
		When I click the button select-y
		Then I see selected has the text y
		When I click the button select-none
		Then I see selected has the text nothing
